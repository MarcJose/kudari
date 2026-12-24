# Patched dependencies

Copies of crates from crates.io with fixes that are not released yet. Each copy is the
published version with the change named here and nothing else, so it can be compared with the
original. `Cargo.toml` puts the copies of cxx-qt in place of the published versions through
`[patch.crates-io]`; those of the terminal emulator have names of their own, see below.

| Crate | Version | Change | Upstream |
|---|---|---|---|
| `cxx-qt-build` | 0.10.0 | Links the Qt modules in a fixed order instead of the order of a `HashSet`, which differed from build to build. | [KDAB/cxx-qt#1506](https://github.com/KDAB/cxx-qt/pull/1506) |
| `qt-build-utils` | 0.10.0 | Passes `SOURCE_DATE_EPOCH` on to `rcc`, which ran with an empty environment and wrote the build time of generated files into the resources. | [KDAB/cxx-qt#1507](https://github.com/KDAB/cxx-qt/pull/1507) |
| `cxx-qt-build` | 0.10.0 | Takes a build with `DEBUG` set to `false` or `none` for one without debugging, as `is_debug` meant to: its `\|\| debug != "none"` made every build count as one for debugging, so the C++ parts of release builds lacked `QT_NO_DEBUG` and kept the asserts of Qt. | [KDAB/cxx-qt#1510](https://github.com/KDAB/cxx-qt/pull/1510) |
| `qt-build-utils` | 0.10.0 | Runs `qmltyperegistrar` before `qmlcachegen`, which reads the types of the module from the `plugin.qmltypes` that `qmltyperegistrar` writes. Run after it, `qmlcachegen` found none on a clean build, as each release is, and compiled 211 fewer functions of the QML of `kudari-qt` ahead of time; on a later build it took the types of the build before, which can be out of date. | the main branch |

The first two are needed for a reproducible build of Kudari. Once a release of cxx-qt
contains all four, delete these two directories and their lines in `[patch.crates-io]`, and
run `cargo update`.

The crates are under `MIT OR Apache-2.0`, © Klarälvdalens Datakonsult AB, a KDAB Group company.

## The terminal emulator

`alacritty_terminal` 0.26.0 and the parser it uses, `vte` 0.15.0, are copied as published,
without the recorded sessions in `tests/` of `alacritty_terminal` and the example of `vte`,
which their manifests no longer name. They are the packages `kudari-alacritty-terminal` and
`kudari-vte`, with the names of their libraries unchanged, and Kudari uses them by their path.
The originals from crates.io can then stand beside them: `crates/difftest` compares the copies
with them for the same input, the calls of the parser and the screens of the emulator. They carry fixes of faults that freeze or end the
terminals of Kudari, or show the wrong text; `crates/core/src/upstream_tests.rs` has a test
for each, which runs against these copies. A change for speed is tested in the copy itself,
against the way it replaces.

| Crate | Change | Test |
|---|---|---|
| `alacritty_terminal` | When the stack of kitty keyboard modes is full, takes the oldest from it, not from the stack of titles, which panicked when that was empty. | `many_kitty_keyboard_modes_do_not_end_the_terminal` |
| `alacritty_terminal` | Repeats a character no more than a screen and a line, by whole lines fewer, which ends with the same screen and cursor; a character of no width at most 16 times. | `a_repeat_ends_as_writing_the_character_that_often` |
| `alacritty_terminal` | Parses output 512 bytes at a time, and once it has held the terminal for 8 ms, lets those waiting for it have it first. | `costly_output_lets_others_have_the_terminal` |
| `alacritty_terminal` | Each time it lets others have the terminal while it parses, sends what came through the channel meanwhile, as Ctrl+C, to the program, and takes a new size and a shutdown, rather than after all output read so far is parsed. | `input_reaches_the_program_while_its_costly_output_is_parsed` |
| `alacritty_terminal` | On the last line of the screen below the scrolling region, where a line feed does not move on, marks no line as going on in the next and leaves no spacer for a wide character there. | `a_wide_character_below_the_scrolling_region_keeps_the_cursor_in_the_grid`, `the_last_line_below_the_scrolling_region_goes_on_in_no_other` |
| `alacritty_terminal` | Reads the PTY into a buffer of 64 KiB on the heap, which doubles up to 1 MiB only while output piles up for the locked terminal and returns to 64 KiB once the PTY is read dry and the buffer was not full for a second, instead of a zeroed buffer of 1 MiB on the stack of every thread. | `a_terminal_that_reads_little_holds_a_small_buffer` in `crates/core/tests/pty_memory.rs` |
| `alacritty_terminal` | On Windows, gives an error where creating a pseudo console fails and warns where resizing it does, instead of asserting. | `a_pseudo_console_that_fails_is_an_error_not_a_panic` |
| `alacritty_terminal` | Keeps a screen of rows in reserve as the history grows, never more than the history can hold, instead of 1,000 rows at the first line that goes into it: a terminal that scrolled a little, or whose history is short, holds about the rows it uses. | `a_short_history_takes_no_room_beyond_it`, `a_history_takes_room_as_it_fills` in `crates/core/tests/reflow_memory.rs` |
| `alacritty_terminal` | On Windows, the thread that reads ConPTY into a pipe tells of output only once a read found the pipe empty, and a read stops after 64 KiB: where it stopped before the pipe was empty, it registers again, and registering tells of output in the pipe at once and otherwise has the pipe tell once some comes. Output of more than 64 KiB at once, as a full screen in colors, froze the terminal for ever. | `output_of_more_than_64_kib_at_once_reaches_the_terminal_under_conpty` |
| `alacritty_terminal` | On Windows, loads `conpty.dll` from the folder of the program or from Windows only, where it looked in the working directory and the folders of `PATH` as well. | `a conpty.dll in the working directory is not loaded` in `tests/windows/gui.ps1` |
| `alacritty_terminal` | On Windows, loads the API of the pseudo console once for all terminals, where it looked for `conpty.dll` with each, and gives each of the two pipes between the console host and the terminal 256 KiB instead of 1 MiB, which each terminal reserved. | Measured with `tests/windows/bench.ps1`: 1.1 MB less private memory per terminal, no load slower |
| `alacritty_terminal` | Deletes characters (DCH) from the cursor to the end of the line at most, not before it. | `deleting_past_the_end_of_the_line_keeps_what_is_before_the_cursor` |
| `alacritty_terminal` | Erasing to the cursor (ED 1) from the second line erases the first as well. | `erasing_to_the_cursor_erases_the_lines_above` |
| `alacritty_terminal` | Deleting a half of a wide character (DCH) deletes all of it, and leaves no second half alone at the cursor. | `deleting_a_half_of_a_wide_character_deletes_all_of_it`, `deleting_half_of_a_wide_character_leaves_a_cursor_that_moves` |
| `alacritty_terminal` | A copy to the end of a line takes the wide character that wrapped from the line after, not the first cell of the line before. | `copying_to_the_end_of_a_line_takes_the_wide_character_that_wrapped` |
| `alacritty_terminal` | A narrower grid keeps as many lines of output as before, counting a line that wraps into more rows once, so that a wider one gets the history back. | `a_narrower_and_wider_grid_keeps_a_full_history` |
| `alacritty_terminal` | Waits for the terminal where the PTY has nothing new to read, instead of reading again at once while others hold it. | `the_thread_of_the_pty_waits_for_the_terminal_without_spinning` |
| `alacritty_terminal` | A wider grid gives each row room for its new columns only, where `resize_with` doubled it for every row of the history and the rows kept it; a narrower one cuts off empty cells without a new row for them, and gives back room beyond a quarter more than the new width. | `three_columns_more_take_little_more_memory`, `a_terminal_as_narrow_as_before_gives_the_memory_back` in `crates/core/tests/reflow_memory.rs` |
| `vte` | In the ground state, prints and executes the ASCII at the start of a run byte by byte, without checking and decoding it as UTF-8 first; the rest of the run goes the way it went. | `ascii_way_performs_what_decoding_performs` in `vte`, against that way |
| `vte` | Takes the digits and separators of the parameters of a CSI in one go, the parameter kept in a local until they end, rather than through the state machine for every byte; any other byte goes through it as before. | `csi_parameters_in_one_go_perform_what_the_state_machine_performs` in `vte`, against the state machine |
| `vte` | Hands a run of more than one printable ASCII character on at once, to `Perform::print_str` and `Handler::input_str`, which print each character on their own unless a handler knows better; a repeat (REP) after it repeats its last character. | `a_repeat_after_a_run_repeats_its_last_character`, and the tests of `vte` |
| `alacritty_terminal` | Writes such a run a line at a time where nothing but the characters changes: the ASCII charset, no insert mode, lines that wrap, and no wide character or spacer where it goes; character by character elsewhere. The cursor, the wrapping and the damage end as after writing them one by one. | `printable_runs_leave_the_terminal_as_characters_one_by_one`, against `Term::input_by_character` |
| `vte` | Hands a repeat (REP) to the handler as one call, `Handler::repeat`, which repeats as before unless the handler knows better. | `repeating_a_character_fills_no_more_than_the_screen` |
| `vte` | Where the PTY cut a character of more than one byte in two, takes no more bytes than that character when it is whole, and executes it as when it comes in one piece if it is a C1 control. What followed it, as the space in `ä ö`, was lost where the start of another such character came within three bytes, and a C1 control was printed. | `a_character_cut_in_two_keeps_what_follows_it`, `c1_controls_in_utf8_execute_however_the_output_is_cut` in `vte`; `crates/difftest` against the original fed at once |
| `alacritty_terminal` | Where a scrolling region below the top of the screen scrolls, leaves the view of the history where it is, as no line goes into the history. It moved the view up for each line, beyond the history, and the next frame panicked. As on the main branch of `alacritty_terminal`. | `scrolling_a_region_while_the_history_is_shown_keeps_the_view_in_the_history` |
| `alacritty_terminal` | A search takes the cell after a wide character for its spacer only where it is one. Where output had erased the spacer, it skipped what came there. As on the main branch of `alacritty_terminal`. | `a_search_finds_what_follows_a_wide_character_without_its_spacer` |
| `alacritty_terminal` | Keeps at most 9 characters of no width on a cell, as the main branch of `alacritty_terminal` does. It kept each one, and a program could fill the memory through a single cell. | `characters_without_width_take_no_more_than_a_few_places_of_a_cell` |
| `alacritty_terminal` | Closes the PTY before it waits for the shell, which it did the other way round. On macOS, a program that ends while its output was not read yet waits until it is read, so the thread that closed a terminal with such a program waited for ever. | `a_terminal_closes_while_its_program_writes_what_nobody_reads` |
| `vte` | A link in the documentation of `advance_until_terminated` leads to `Parser::advance`, not to a method that `Perform` does not have. | `cargo doc` without a warning |

Once releases of both carry a fix, delete it here; once they carry all of them, delete both
directories and their lines in `[patch.crates-io]`, update the versions in `Cargo.toml`, and
run `cargo update`. `alacritty_terminal` is under `Apache-2.0`, `vte` under
`Apache-2.0 OR MIT`, © the authors of Alacritty.
