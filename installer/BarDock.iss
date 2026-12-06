; BarDock's Windows installer (Inno Setup 6.6 or newer, for the dark wizard).
; Built by Scripts/installer.sh, which passes:
;   /DSourceDir=<folder with the framework-dependent BarDock.exe>   (out/small from Scripts/build.sh small)
;   /DAppVersion=<version>                                          (from BarDock.csproj)
;
; Installs for the current user only, without asking for admin, into %LOCALAPPDATA%\Programs\BarDock, a
; folder BarDock can write to, so its own updater can keep swapping the exe there. If the .NET 10 Desktop
; Runtime is missing, it downloads Microsoft's installer and runs it (that one asks for admin itself).

#ifndef SourceDir
  #define SourceDir "..\out\small"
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
SetupIconFile=..\assets\BarDock.ico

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

OutputDir=..\dist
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
; Only the exe, as in the small zip: the framework-dependent single-file build. The README rides along
; because the updater refreshes it when it's there.
Source: "{#SourceDir}\BarDock.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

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
; Settings in %APPDATA%\BarDock are the user's: they stay.

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  DotNetUrl = 'https://aka.ms/dotnet/10.0/windowsdesktop-runtime-win-x64.exe';
  DotNetFile = 'windowsdesktop-runtime-win-x64.exe';

var
  DownloadPage: TDownloadWizardPage;
  DotNetChecked: Boolean;

{ True if some 10.x version of the .NET Desktop Runtime (x64) is installed. }
function HasDesktopRuntimeIn(const Dir: String): Boolean;
var
  F: TFindRec;
begin
  Result := False;
  if FindFirst(Dir + '\10.*', F) then
  try
    repeat
      if (F.Attributes and FILE_ATTRIBUTE_DIRECTORY) <> 0 then
      begin
        Result := True;
        Exit;
      end;
    until not FindNext(F);
  finally
    FindClose(F);
  end;
end;

function HasDotNet10: Boolean;
begin
  Result := HasDesktopRuntimeIn(ExpandConstant('{commonpf64}\dotnet\shared\Microsoft.WindowsDesktop.App'))
    { On Arm64 Windows the x64 runtime lives in its own subfolder. }
    or HasDesktopRuntimeIn(ExpandConstant('{commonpf64}\dotnet\x64\shared\Microsoft.WindowsDesktop.App'));
end;

procedure InitializeWizard;
begin
  DownloadPage := CreateDownloadPage('Downloading .NET (about 60 MB)',
    'BarDock runs on Microsoft''s free .NET 10 Desktop Runtime. Windows will ask for permission to install .NET.',
    nil);
  DownloadPage.ShowBaseNameInsteadOfUrl := True;
end;

{ Downloads and runs the .NET installer. Returns '' when .NET is there afterwards, else what went wrong. }
function InstallDotNet: String;
var
  Code: Integer;
begin
  Result := '';
  DownloadPage.Clear;
  { No fixed SHA-256: the link always points at Microsoft's newest 10.x, served over HTTPS. }
  DownloadPage.Add(DotNetUrl, DotNetFile, '');
  DownloadPage.Show;
  try
    try
      DownloadPage.Download;
    except
      if DownloadPage.AbortedByUser then
        Result := 'The download was stopped.'
      else
        Result := 'Couldn''t download .NET: ' + GetExceptionMessage;
      Exit;
    end;

    DownloadPage.SetText('Installing .NET...', 'Windows will ask for permission to install .NET.');
    DownloadPage.AbortButton.Hide;
    DownloadPage.ProgressBar.Style := npbstMarquee;
    { The .NET installer raises its own UAC prompt. /passive shows its progress window: with /quiet it has
      none, and Windows then only flashes the prompt in the taskbar instead of putting it in front. }
    if not Exec(ExpandConstant('{tmp}\' + DotNetFile), '/install /passive /norestart', '',
                SW_SHOWNORMAL, ewWaitUntilTerminated, Code) then
      Result := 'Couldn''t start the .NET installer: ' + SysErrorMessage(Code)
    else if not HasDotNet10 then
    begin
      if Code = 1602 then
        Result := '.NET wasn''t installed: permission was declined.'
      else
        Result := Format('.NET wasn''t installed (code %d).', [Code]);
    end;
    { 3010 means it worked but wants a restart later; BarDock runs fine before that. }
  finally
    DownloadPage.ProgressBar.Style := npbstNormal;
    DownloadPage.AbortButton.Show;
    DownloadPage.Hide;
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Error: String;
begin
  Result := True;
  { The Choices page is the last one before installing (the Ready page is off); wpReady covers silent runs. }
  if ((CurPageID = wpSelectTasks) or (CurPageID = wpReady)) and not DotNetChecked then
  begin
    if HasDotNet10 then
      DotNetChecked := True
    else
    begin
      Error := InstallDotNet;
      if Error = '' then
        DotNetChecked := True
      else if SuppressibleMsgBox(Error + #13#10#13#10 +
          'BarDock needs .NET to run. Install BarDock anyway? Windows will offer .NET again when BarDock first opens.',
          mbError, MB_YESNO, IDNO) = IDYES then
        DotNetChecked := True
      else
        Result := False; { stay here: Install tries again, Cancel quits }
    end;
  end;
end;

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
  { Needs .NET; without it Windows would show a ".NET is missing" box instead. }
  if TaskbarStillHidden and HasDotNet10 and FileExists(ExpandConstant('{app}\BarDock.exe')) then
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
