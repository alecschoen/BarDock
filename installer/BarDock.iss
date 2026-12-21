; BarDock's Windows installer (Inno Setup 6.6 or newer, for the dark wizard). Since 0.17 BarDock.exe needs
; nothing else installed, so there's no .NET step any more.
; Built by tools/installer (tools/release runs it), which passes:
;   /DSourceDir=<folder with BarDock.exe and README.md>   (the stripped exe, as in the release zips)
;   /DAppVersion=<version>
;
; Installs for the current user only, without asking for admin, into %LOCALAPPDATA%\Programs\BarDock, a
; folder BarDock can write to, so its own updater can keep swapping the exe there. Same AppId and folder as
; the installers before 0.17, so it replaces an older install in place (settings in %APPDATA%\BarDock are shared).

#ifndef SourceDir
  #define SourceDir "..\dist\stage\BarDock"
#endif
#ifndef AppVersion
  #define AppVersion GetVersionNumbersString(SourceDir + "\BarDock.exe")
#endif

[Setup]
; Never change the AppId: it's how a new installer finds and replaces the old one.
AppId={{E972EF04-0684-4A7E-BF38-BC21874BFD3E}
AppName=BarDock
AppVersion={#AppVersion}
AppVerName=BarDock {#AppVersion}
AppPublisher=alecschoen
AppPublisherURL=https://github.com/alecschoen/BarDock
AppSupportURL=https://github.com/alecschoen/BarDock/issues
AppUpdatesURL=https://github.com/alecschoen/BarDock/releases
VersionInfoVersion={#AppVersion}
UninstallDisplayName=BarDock
UninstallDisplayIcon={app}\BarDock.exe
SetupIconFile=..\res\BarDock.ico

PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\BarDock
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableWelcomePage=no
DisableReadyPage=yes
ShowLanguageDialog=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041

WizardStyle=modern dark

; Restart Manager closes a running BarDock before its exe is replaced; [Code] force-closes it if that fails.
CloseApplications=yes
RestartApplications=no

OutputDir=..\dist\release
OutputBaseFilename=BarDock-{#AppVersion}-setup
Compression=lzma2/ultra64
SolidCompression=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[Messages]
SetupWindowTitle=Install BarDock
WelcomeLabel1=Welcome to BarDock
WelcomeLabel2=A top bar and dock for Windows 11, with your apps, your stacks of files and the music that's playing.%n%nThis installs it for you only; it doesn't need admin.
WizardSelectTasks=Choices
SelectTasksDesc=How should BarDock start?
SelectTasksLabel2=You can change these later in BarDock's settings.
WizardInstalling=Installing
InstallingLabel=Putting BarDock on this PC.
FinishedHeadingLabel=BarDock is installed
FinishedLabelNoIcons=BarDock is ready. The first time it opens, it walks you through a short setup.
FinishedLabel=BarDock is ready. The first time it opens, it walks you through a short setup.
ClickFinish=Click Finish to close this window.

[Tasks]
Name: "startup"; Description: "Start BarDock when I sign in"
Name: "startmenu"; Description: "Add to the Start menu"
Name: "desktopicon"; Description: "Desktop shortcut"; Flags: unchecked

[Files]
; The exe, as in the release zips. The README rides along because the updater refreshes it when it's there.
Source: "{#SourceDir}\BarDock.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\BarDock"; Filename: "{app}\BarDock.exe"; Tasks: startmenu
Name: "{autodesktop}\BarDock"; Filename: "{app}\BarDock.exe"; Tasks: desktopicon

[Registry]
; The same value BarDock's own "Start with Windows" switch writes, so the two never double up.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "BarDock"; \
  ValueData: """{app}\BarDock.exe"""; Tasks: startup
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "BarDock"; \
  Flags: deletevalue; Tasks: not startup

[Run]
Filename: "{app}\BarDock.exe"; Description: "Open BarDock now"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Left behind by BarDock's updater when it swaps the exe.
Type: files; Name: "{app}\BarDock.old*.exe"
; The folder, even when it was there before this install (Inno only removes folders it made). The log is in
; %APPDATA%\BarDock with the settings, which stay.
Type: dirifempty; Name: "{app}"
; Settings in %APPDATA%\BarDock are the user's: they stay.

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

procedure CurPageChanged(CurPageID: Integer);
begin
  { With the Ready page off, the Choices page's button starts the install. }
  if CurPageID = wpSelectTasks then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall)
  else if CurPageID = wpFinished then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonFinish)
  else
    WizardForm.NextButton.Caption := SetupMessage(msgButtonNext);
end;

{ The taskbar-hidden marker BarDock keeps while it hides the Windows taskbar. }
function TaskbarStillHidden: Boolean;
begin
  Result := FileExists(ExpandConstant('{userappdata}\BarDock\taskbar-state.txt'));
end;

procedure RestoreTaskbar;
var
  Code: Integer;
begin
  if TaskbarStillHidden and FileExists(ExpandConstant('{app}\BarDock.exe')) then
    Exec(ExpandConstant('{app}\BarDock.exe'), '--restore-taskbar', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

{ Fallback for when Restart Manager didn't close it (or for the uninstaller, which doesn't use it). }
procedure StopBarDock;
var
  Code: Integer;
begin
  if Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM BarDock.exe', '', SW_HIDE, ewWaitUntilTerminated, Code)
     and (Code = 0) then
  begin
    Log('Closed a running BarDock.');
    Sleep(500); { let Windows release the exe }
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
    StopBarDock
  else if CurStep = ssPostInstall then
    { A force-closed BarDock leaves the taskbar hidden; the new exe puts it back. "Open BarDock now"
      hides it again. }
    RestoreTaskbar;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Value: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    StopBarDock;
    RestoreTaskbar; { while the exe is still there }
    { Remove the sign-in entry, whether the installer or BarDock's own switch made it, but not one that
      points at a copy of BarDock somewhere else. }
    if RegQueryStringValue(HKCU, RunKey, 'BarDock', Value)
       and (Pos(Lowercase(ExpandConstant('{app}\BarDock.exe')), Lowercase(Value)) > 0) then
      RegDeleteValue(HKCU, RunKey, 'BarDock');
  end;
end;
