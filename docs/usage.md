# Using Kudari

F12 on Plasma, Ctrl+F12 on Windows, brings Kudari down and sends it away again, and starting `kudari` a second time does
the same. Sway, Hyprland and niri take no shortcut from programs, so the first start shows a line
for their configuration there, ready to copy. On any other desktop, create a shortcut in its
settings that runs the command `kudari`. The settings of Kudari are behind the menu button in the bar at the bottom. `man kudari`
describes the command line, the D-Bus interface and the files.

## Coming from Yakuake

The first start offers to take over window settings and keyboard shortcuts from
Yakuake, and font, transparency, history, cursor and other terminal options from Konsole's
default profile. These files
are only read. The import is also available later under Settings → Behavior. If Yakuake
uses the same global shortcut, Kudari asks before taking it over.

## Customizing

- The field above the pages of the settings searches all of them. It forgives typing errors
  and missing accents, and finds a setting by its English name in every language. On Plasma,
  this needs Kirigami Addons 1.16 or later; before that, the field looks only through the
  titles of the pages.
- There is a single bar at the bottom: Plasma's own tabs, which show the title of their
  terminal and scroll when they do not fit, and the buttons of the window, with icons from
  the icon theme. It looks like the rest of the desktop and follows it when it changes. The
  slim grip below it changes the height; on GNOME and COSMIC, it is the lower edge of the window.
- The terminal takes its colors from the Plasma theme, so there are no color schemes to
  maintain. Colors that would be hard to read on its background get closer to the text color.
  Under Settings → Appearance, you can choose a fixed Plasma theme for the terminal instead.
  On Sway, Hyprland, niri and other desktops, light or dark, the accent color and the fonts
  come from the settings that `xdg-desktop-portal` tells, for the window as well. With
  `QT_QPA_PLATFORMTHEME` set to a platform theme such as `qt6ct`, Kudari leaves the look to that.
- The command and start directory of new terminals, the title format, mouse behavior
  and the terminal bell are under Settings → Terminal Behavior. So are environment
  variables for new terminals, one `NAME=value` a line, a title format of its own for
  terminals that run `ssh`, and the Kitty keyboard protocol, off by default, which lets
  programs tell apart keys that terminals usually mix up. The command understands
  quotes and backslashes but no shell syntax. Use `sh -c '...'` for that. If it cannot
  start, the terminal says so and opens the login shell.
- Margins, line numbers, a vertical line, the badge, cursor and tab colors are under
  Settings → Terminal. A single tab gets its own color from its context menu.
- A background opacity below 100%, on the same page, lets the desktop show through, blurred
  where the desktop can do that: on Plasma, Hyprland, niri, COSMIC and Windows 11.
- On a Mac, the common shortcuts are those of its other programs: `⌘C` and `⌘V` copy and paste, `⌘T`
  opens a tab, `⌘1` to `⌘0` go to one, `⌘W` closes the terminal, `⇧⌘W` the tab, and `⌘D` and `⇧⌘D`
  split the terminal. The menus and Settings → Shortcuts show them all.
- Ctrl+Shift+M opens the main menu and Ctrl+Shift+B the menu of the active tab, so that
  everything in them, the color of a tab as well, works without a mouse.
- The menu of the button for new sessions has New Session With, which opens a tab with another
  shell. On Linux and macOS, it offers the installed ones of Bash, Zsh, `fish`, `nu`,
  PowerShell, `ksh` and `tcsh`, on Windows the Command Prompt, Windows PowerShell,
  PowerShell 7 and the WSL distributions. Settings → Terminal Behavior → Shell chooses the one
  new tabs start with; without a choice, that is the login shell on Linux and macOS. A command
  in the settings takes precedence over that shell, but not over New Session With.
- On Windows, with Shell integration on, as it is by default, Kudari sets up the prompt of the
  shells, so that a tab knows its directory and agents type only at the prompt.
- With Keep the window open when another window gets the focus, under Settings → Behavior,
  Keep the window above other windows keeps it on top of them, as it does by default.
  On KDE Plasma and Windows, Settings → Appearance → Draw terminals chooses between the
  graphics card and the processor; by default, Kudari uses the graphics card where it can. A
  window hidden for a minute gives its graphics memory back, which Settings → Window → Free graphics memory when
  hidden for changes or turns off.
- Before Kudari closes a tab or a terminal in which a program runs, it asks. Settings → Behavior →
  Ask before closing a session or terminal changes that: Never turns the question off, and Always
  asks at a prompt as well. Windows does not tell what runs in WSL, so there only Always asks. A
  session that is protected from closing always asks. Any other closes without a question when a
  script or an AI agent does it.
- Konsole's `.keytab` files go into `~/.local/share/kudari/keytabs/`, on Windows into
  `%APPDATA%\Kudari\keytabs\` and on macOS into `~/Library/Application Support/Kudari/keytabs/`,
  and you choose one under Settings → Terminal Behavior. They only change the keys they name.
- The context menu of a terminal adjusts its scrollback and mouse tracking for that
  terminal alone. It also saves or prints the whole output, and Auto Save Output writes it
  to a file you choose again and again, every 10 seconds by default (Settings → Terminal
  Behavior → Auto save interval). Search the Web looks the selected text up with
  DuckDuckGo, Open File Manager shows the directory of the terminal, and Send Signal sends
  the program in it a signal such as STOP, CONT, INT or KILL; on Windows, only INT, TERM
  and KILL. "One-Shot Monitors" in the tab menu ends a monitor after its first alert.
- Files dropped on a terminal become their quoted paths. With Ask what to do with dropped
  files, under Settings → Terminal Behavior, a menu offers to copy, move or link them to the
  directory of the terminal instead. On GNOME and COSMIC, a file that is there already stays as
  it is, and the new one gets a number; Plasma asks.
- Selected text can be dragged to another terminal or program, by default with Ctrl held.
- A double click on the scrollbar sets or removes a marker. Search matches appear there
  while "Highlight All Matches" is on.
- A program that uses the mouse, such as an editor, gets the clicks and marks text itself. Hold
  Shift to select in Kudari instead; the context menu says so below Copy.
- Locking the keyboard input of a session, in the menu of its tab, keeps the mouse from the
  programs in it as well: a click selects as with Shift held, and the wheel scrolls the
  history instead of sending arrow keys or reports of the wheel.
- With a key chosen under Settings → Terminal Behavior → Hold to number the links on
  screen, holding it numbers the links that the terminal shows, and the keys 1 to 9 open
  them, counted from the top or, with Number the links from the bottom, from the bottom.
- File links accept `name:line:column`. With an editor command such as
  `kate --line LINE --column COLUMN PATH`, they open at that position.
- A file on a drive that does not answer within 50 ms, such as a share whose server is
  gone, is no link until it answers again; Kudari goes on meanwhile. Paths under an
  automount that is not mounted yet, such as `/net/host`, are never links, also not through
  a symbolic link: looking at them would mount the drive.

## Security

- The methods `runCommand` and `runCommandInTerminal` for scripts are off by default,
  because any program of the same user could run commands through them. Enable
  them under Settings → Security if a script needs them. They type nothing into a
  terminal whose keyboard input you locked, and answer with an error that says so.
- Pasted text loses its control characters, so it cannot end a bracketed paste or
  inject terminal sequences. Pasting line breaks into a program without bracketed
  paste asks for confirmation.
- Programs can write to the clipboard through OSC 52, up to 1 MiB at a time, but not
  read it. Under Settings → Security → Clipboard, you can let no program copy, or only
  the active terminal, while the window has the focus; a copy that is not allowed is then
  dropped, and a notification says so.
- Links open on Ctrl+click or from the context menu, and only for `http`, `https`
  and `mailto`, unless you change the list under Settings → Terminal Behavior. Paths to
  existing files work the same way, except executables and `.desktop` files, which are
  never started. A `mailto` link keeps only the recipients, the subject and the body:
  fields such as `attach`, with which some mail programs add files to the mail, go.
- A link that a program sets with OSC 8 can show other text than its address. Where they
  differ, the address shows when the pointer rests on the link, and the context menu
  always names it.

## AI agents

An AI agent such as Claude Code can read the terminals and, if you allow it, work in them.
Its client starts `kudari mcp`, which offers the running Kudari over the
[Model Context Protocol](https://modelcontextprotocol.io). For Claude Code:

```sh
claude mcp add --scope user kudari -- kudari mcp
```

Other clients take the command `kudari` with the argument `mcp`, for example as
`{"mcpServers": {"kudari": {"command": "kudari", "args": ["mcp"]}}}`. On COSMIC, the command is
`kudari-cosmic`, and on GNOME `kudari-gnome`. With the package `kudari` installed as well, `kudari` also
works there.

The agent can list the sessions and terminals, read a terminal, type into it, press keys
such as Ctrl+C, and open and close sessions of its own. Settings → Security → AI Agents
decides what it may do:

- **Allow AI agents to read terminals** is off. Switched on, an agent sees everything the
  terminals show, including passwords or tokens that appeared there.
- **Allow AI agents to control terminals** is off. Switched on, an agent can type, press
  keys, and open and close sessions. It can close only the sessions it opened, and never
  types into a terminal whose keyboard input you locked.
- **Ask before running their commands** is on. An agent then types only at the shell
  prompt, not into a running program, and never presses Return: you see each command in
  the terminal and run it yourself. "At the prompt" means that the line editor of the shell
  is active, which bash, zsh and fish show with bracketed paste, and PowerShell with the
  marks of Kudari's shell integration. A script that asks a question gets nothing from an
  agent, and shells without either, such as dash or the Command Prompt, need this switched
  off. Escape is not available either, since together with the next text it could trigger a
  key binding of the shell that runs the line, nor is Ctrl+D, which could end the shell. Ctrl+C to stop a program always works. Switched off,
  an agent runs commands and answers prompts of programs on its own.

Once switched on, Kudari still asks you before each new agent gets access. The question
names the program that started `kudari mcp`, for example `claude`, as that program calls
itself, and tells whether it was started in a tab of Kudari and in which one. Allow it only
if you started that agent yourself. The answer holds until the agent ends, so an agent that starts
anew asks again, and so does every other program. While an agent has access, an eye button
appears in the bar, and a click on it ends the access. Changing the settings for
agents ends every access as well.

`kudari mcp` has no rights of its own: it asks the running Kudari over D-Bus, through the
interface `io.github.marcjose.kudari.Agent` on `/kudari/agent`, which follows the same
settings. Like the rest of the D-Bus interface, it is open to every program of your user,
which is why Kudari asks before each agent. On Windows, it connects through a named pipe
that only your user can open, and on macOS through such a socket. Programs choose their own names, so the name
in the question is a hint, not proof.

## Scripts

Scripts can open sessions, split terminals, name tabs and run commands. The names of the methods match
Yakuake's, and are the same everywhere; only the way to them differs.

On Windows and macOS, `kudari call` takes the method and what it needs, prints what comes of it, and ends
with an error when there is nothing to call or Kudari refuses. For example, this opens a new session and
names its tab, here in PowerShell:

```powershell
$session = kudari call addSession
kudari call setTabTitle $session build
```

`kudari call --help` lists all methods. On macOS, the program is
`/Applications/Kudari.app/Contents/MacOS/kudari`. Only programs of your user can do that. Kudari has to
run already.

On Linux, scripts use D-Bus on every desktop. The service `io.github.marcjose.kudari` offers the interface
`io.github.marcjose.kudari` on `/kudari/window`, `/kudari/tabs` and `/kudari/sessions`. For example, this
opens a new session:

```sh
qdbus6 io.github.marcjose.kudari /kudari/sessions addSession
```

Without the tools of Qt, `gdbus` from GLib does the same:

```sh
gdbus call --session --dest io.github.marcjose.kudari --object-path /kudari/sessions \
    --method io.github.marcjose.kudari.addSession
```

With the package `kudari`, a call also starts Kudari when it is not running.

## What a desktop lacks

Kudari does the same everywhere, unless the desktop has no way for it. The settings leave out what does
not work there:

- **GNOME** lets no program place its window, keep it above others or take a key from anywhere. The
  extension that comes with Kudari does all three. Without it, the settings for these are missing.
- GNOME has no tray either. Where an extension brings one, as on Ubuntu, Kudari shows its icon there.
- Only Plasma, Hyprland, niri, COSMIC and Windows 11 can blur what shines through the window.
- On COSMIC, Sway, Hyprland and niri, the window is part of the desktop as a panel is, so it always stays
  above the windows of other programs.
- The themes for the border and background of the window are those of Plasma. On GNOME, COSMIC, Windows
  and macOS, the window looks like those of the desktop.
