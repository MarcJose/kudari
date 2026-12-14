<!-- The title follows Conventional Commits, as it becomes the commit: `fix: ...`, `feat: ...`. -->

## What and why

<!-- Closes #N for an idea, Fixes #N for a bug, so that the merge closes the issue. -->

## How you tested it

<!-- Which checks ran, and what you tried by hand, on which system. -->

- [ ] `tests/check.py` passes
- [ ] `cargo build --features test-hooks && tests/gui/run.sh` passes, if the change touches the window or the terminal
- [ ] `tests/windows/run.py` passes, if the change touches the Windows front end
- [ ] Every commit is signed off (`git commit -s`)
- [ ] New texts have German and British English translations in `po/`, or the description says that they are missing
