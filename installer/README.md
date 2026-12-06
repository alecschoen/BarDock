# Windows installer

`BarDock.iss` is an [Inno Setup](https://jrsoftware.org/isinfo.php) 6 script for
`dist/BarDock-<version>-setup.exe`. It installs the small build (the one that
needs the .NET 10 Desktop Runtime) for the current user, without admin, into
`%LOCALAPPDATA%\Programs\BarDock`. If .NET 10 isn't there, it downloads
Microsoft's installer and runs it; that one asks for admin itself.

## Building it on Linux

```bash
Scripts/build.sh small     # makes out/small/BarDock.exe
Scripts/installer.sh       # makes dist/BarDock-<version>-setup.exe
```

`Scripts/installer.sh [<folder with BarDock.exe>] [<version>]` defaults to
`out/small` and the version in `BarDock.csproj`. It needs `wine` and `curl`.

The first run makes a Wine prefix in `~/.cache/bardock-wine` (never `~/.wine`)
and installs Inno Setup into it, after checking the download's size and
SHA-256. To update Inno Setup, change `inno_version`, `inno_sha256` and
`inno_size` in the script and delete that folder.

## On Windows

Install [Inno Setup](https://jrsoftware.org/isdl.php) 6.6 or newer and run:

```
ISCC /DSourceDir=..\out\small /DAppVersion=0.10 installer\BarDock.iss
```

Never change the `AppId` in the script: it's how a newer installer finds the
installed copy.
