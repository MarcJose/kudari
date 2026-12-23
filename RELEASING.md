# Releasing Kudari

This guide is for the maintainers. What a release contains, and how to check and rebuild it,
is in [docs/releases.md](docs/releases.md). The commands here release version 1.2.0, as an
example.

## Checklist

1. [Renew what the workflows pin](#before-a-release), and measure again if the speed or the
   memory changed.
2. [Prepare the release](#preparing-the-release) with `tools/release.py`, write its section of
   `CHANGELOG.md`, and merge its pull request.
3. [Tag the merge](#tagging-the-release) with `tools/release.py --finish`, push the tag, and
   wait until the release workflow has published.
4. [Update the AUR](#the-aur): the `-bin` packages in this repository, then on the AUR.
5. [Submit the release to winget](#winget).

A pre-release such as 1.2.0-rc.1 ends after the third step.

## Before a release

`tools/update-pins.py --check` reports which container images of the workflows, package of
ConPTY and `rustup-init` are behind; without `--check`, it renews them. Dependabot does not
see these. As there, a release waits a week before the tool takes it. `--no-wait` skips that, as
for a fix of a vulnerability. Only the image of openSUSE Tumbleweed never waits, as it has to
fit the packages on the mirrors.

When a release changes the speed or the memory of Kudari, `BENCHMARK.md` gets new numbers,
measured with the commands at its end.

## Preparing the release

Commit messages follow Conventional Commits, as [CONTRIBUTING.md](CONTRIBUTING.md)
describes, so that the changelog and the next version can come from them. Run on `main`

```sh
tools/release.py            # or tools/release.py 1.2.0 to choose the version
```

It takes the next version from the commits since the last release (git-cliff) and commits on
the new branch `release/1.2.0`:

- the version in `Cargo.toml` and `Cargo.lock`, those of `crates/cosmic` and `crates/gnome`, the lock
  files of `fuzz` and `crates/winui`, and the man page (CMake and the program read it from `Cargo.toml`)
- an entry in the metainfo of both interfaces, with a link to the page of the release
- the version in the commands of the README and of `docs/releases.md`, and in the examples of the issue
  forms. A pre-release leaves them at the latest release.
- a section in `CHANGELOG.md`, made from the commits

The section becomes the text of the release. Rewrite it for the people who use Kudari, and
amend the commit. `tools/release.py --check` tells whether all the files agree, and
`tests/check.py` runs it.

`main` takes changes through pull requests only, the release too:

```sh
git push origin release/1.2.0
gh pr create --base main --title 'chore(release): 1.2.0'
```

## Tagging the release

Once the checks pass and the pull request is merged:

```sh
git switch main && git pull
tools/release.py --finish 1.2.0
git push origin v1.2.0
```

`--finish` tags the merge on `main` once it matches `origin/main`, with the changelog section
as the message. The tag waits for the merge, as the rules of the repository keep tags of
releases from moving: a tag pushed before a correction to the pull request would cost the
version.

Pushing the tag starts `.github/workflows/release.yml`. It runs the CI and security checks,
builds a source tarball with all crates and its SBOMs for `kudari`, `kudari-cosmic` and
`kudari-gnome`, builds the package from each twice on separate runners and compares them, builds the
`.deb` and `.rpm` packages, those of Windows and `Kudari.app` for macOS, and publishes everything with checksums, signatures and build provenance.
`tools/dist.sh` makes the source tarball and the package locally.

The workflow publishes only after every other job passed. If one fails, nothing is out yet:
correct it on `main` and release the next version. To keep the version, an administrator has
to switch off the rule `protect-release-tags` and delete the tag, before `--finish` sets it
again on the corrected `main`.

## The AUR

`packaging/aur/` holds the files of the packages on the AUR, and of those for COSMIC and GNOME:

- `kudari-bin`, `kudari-cosmic-bin` and `kudari-gnome-bin` install the package of a release, so each
  release needs an update.
- `kudari-git`, `kudari-cosmic-git` and `kudari-gnome-git` build `main` from source and take their
  version from the tags. The AUR asks not to push them for a new version alone, only when a PKGBUILD changes
  otherwise.

After a release, update the `-bin` packages and merge the change through a pull request:

```sh
tools/aur.py 1.2.0
```

This sets the version and the checksums of the packages, SHA-256 and SHA-512, and writes every
`.SRCINFO` with `makepkg`. The checksums come from the `SHA256SUMS` and
`SHA512SUMS` of the release, which it downloads with `gh` unless `--sums DIRECTORY` names
the directory that holds them. Pre-releases stay out, as pacman would order them after the
release.

`tests/check.py` checks the PKGBUILDs with `namcap` and that each `.SRCINFO` is up to date.
The CI builds each package with `tests/aur.sh`, installs it and starts the program.

Then push the files to the AUR, whose branch is always `master`, with an SSH key that the
account of a maintainer there knows, here for `kudari-bin`:

```sh
git clone ssh://aur@aur.archlinux.org/kudari-bin.git ../aur-kudari-bin
cp packaging/aur/kudari-bin/{PKGBUILD,.SRCINFO,LICENSE} ../aur-kudari-bin/
cd ../aur-kudari-bin
git commit --all --message 'Update to 1.2.0'
git push origin master
```

The files are under 0BSD, as Arch Linux asks for package sources; Kudari itself stays under
MIT.

## winget

winget does not trust the certificate of Kudari, so its manifests install the ZIP archive as
a portable program and put its directory on the path, with the command `kudari`. The release
workflow writes them with `tools/winget.py`, and they come with each release as
`MarcJose.Kudari*.yaml`.

Nothing submits them on its own. On Windows, put the three files into a directory of their
own and check them. The second command needs a terminal of an administrator:

```powershell
winget validate --manifest 1.2.0
winget settings --enable LocalManifestFiles
winget install --manifest 1.2.0
```

Then open a pull request to
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) that adds them under
`manifests/m/MarcJose/Kudari/1.2.0/`, and nothing else.

## The packages for distributions

`tools/linux-package.sh` builds each in a container of its distribution, from the source
tarball and without network for the crates: the `.deb` from `packaging/debian`, the `.rpm`
from `packaging/rpm/kudari.spec`, and from the folder and the spec named after the interface for the
tarballs of `kudari-cosmic` and `kudari-gnome`. Rust comes from `rustup`, as Kudari needs a newer one
than the distributions bring. Before the release takes a package, `lintian` or `rpmlint`
checks it, the package manager installs it with what it depends on, and the installed
Kudari has to start: with Qt to load its QML, for COSMIC to open its window in Sway without a screen.
For GNOME, it has to pass the whole GUI test in the GNOME Shell of the distribution, as the extension
depends on its version. A new version of GNOME Shell needs an entry in
`crates/gnome/extension/metadata.json` once the test passes there. The workflow `linux-packages.yml` does the same on
every pull request that changes how Kudari is built or packaged.

## The packages for macOS

`tools/macos_package.py` makes `Kudari.app`, the disk image and the ZIP archive on a Mac runner, and
needs no secret. A certificate of Apple, which needs a paid account, would spare users the question
before the first start. The Mac runners of GitHub are few: if the job gets none, start it again.

## The certificate for Windows

The Windows packages come from `tools/windows-package.ps1` on a Windows runner, signed with
the certificate in the secrets `WINDOWS_CERTIFICATE` (the PKCS #12 file in Base64) and
`WINDOWS_CERTIFICATE_PASSWORD`. Without them, the release fails.

`tools/windows-certificate.py OUTDIR` makes a new certificate with `openssl`: `signing.pfx`
with the private key, its password in `password.txt` and the public `signing.cer`. With
`--upload`, `gh` stores the first two there. Its subject becomes the publisher of the MSIX
package, so a new subject makes a package that Windows treats as another program.
