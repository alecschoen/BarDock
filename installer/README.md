# Windows installer

`BarDock.iss` is an [Inno Setup](https://jrsoftware.org/isinfo.php) 6 script for
`dist/release/BarDock-<version>-setup.exe`. It installs BarDock for the current
user, without admin, into `%LOCALAPPDATA%\Programs\BarDock`, and replaces an
older install there in place.

## Building it on Linux

`tools/release <version>` builds the exe, the zip and the installer together.
On its own:

```bash
tools/installer <folder with BarDock.exe and README.md> <version>
```

It needs `wine` and `curl`. The first run makes a Wine prefix in
`~/.cache/bardock-wine` (never `~/.wine`) and installs Inno Setup into it,
after checking the download's size and SHA-256. To update Inno Setup, change
`inno_version`, `inno_sha256` and `inno_size` in `tools/installer` and delete
that folder.

## On Windows

Install [Inno Setup](https://jrsoftware.org/isdl.php) 6.6 or newer, put the
stripped `BarDock.exe` and `README.md` in a folder, and run:

```
ISCC /DSourceDir=<that folder> /DAppVersion=0.18 installer\BarDock.iss
```

Never change the `AppId` in the script: it's how a newer installer finds the
installed copy.
