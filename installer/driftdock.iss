; DriftDock installer (Inno Setup 6).
;
; Build it with installer\build.ps1, which compiles a release build first and
; passes the version from Cargo.toml:
;   iscc /DAppVersion=0.2.0 installer\driftdock.iss
;
; It installs for the current user only, into %LOCALAPPDATA%\Programs\DriftDock,
; so it never asks for administrator rights. The same installer updates an
; existing copy: the dock's "Install version X" runs it with /SILENT, and it
; closes the dock, replaces the files and starts the dock again.
; Settings in %APPDATA%\DriftDock are left alone by install, update and uninstall.
;
; With /DSigned it packs programs and an uninstaller that were signed
; beforehand (see build.ps1). The installer itself is signed afterwards.

#ifndef AppVersion
  #error Pass the version: iscc /DAppVersion=x.y.z driftdock.iss (or use build.ps1)
#endif

; Windows file version info only takes numbers, so drop a "-alpha" style suffix.
#if Pos("-", AppVersion) > 0
  #define FileVersion Copy(AppVersion, 1, Pos("-", AppVersion) - 1)
#else
  #define FileVersion AppVersion
#endif

#define AppName "DriftDock"
#define DockExe "driftdock.exe"
#define SettingsExe "driftdock-settings.exe"
#define Bin "..\target\dist\release"
#ifdef Signed
  #define ExeDir "..\target\signing\signed"
#else
  #define ExeDir Bin
#endif
; Also in src\bin\driftdock-settings.rs (KOFI_URL).
#define KofiUrl "https://ko-fi.com/albertlaooo"

[Setup]
; Never change AppId: it's how an update finds the installed copy.
AppId={{CF8CBBC3-5952-45CF-975A-5D7307DFD3E6}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Albert Lao
AppPublisherURL=https://github.com/albertlaooo/DriftDock
AppUpdatesURL=https://github.com/albertlaooo/DriftDock/releases
VersionInfoVersion={#FileVersion}
VersionInfoProductName={#AppName}
; The same text as in the programs, "-alpha" and all: SignPath compares them.
VersionInfoProductTextVersion={#AppVersion}
VersionInfoDescription={#AppName} installer
PrivilegesRequired=lowest
DefaultDirName={autopf}\{#AppName}
DisableProgramGroupPage=yes
DefaultGroupName={#AppName}
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\{#DockExe}
SetupIconFile=..\assets\driftdock.ico
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
#ifdef Signed
SignedUninstaller=yes
SignedUninstallerDir=..\target\signing\uninstaller
#endif
OutputDir=..\target\installer
OutputBaseFilename={#AppName}-{#AppVersion}-setup
; The dock is closed by the [Code] below; Restart Manager is the fallback.
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
; These two are only offered on a fresh install, so an update doesn't undo
; what the user later chose in the settings window.
Name: "autostart"; Description: "Run at startup"; Check: not IsUpgrade
Name: "checkupdates"; Description: "Check for updates automatically (asks GitHub once a day)"; Check: not IsUpgrade
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#ExeDir}\{#DockExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#ExeDir}\{#SettingsExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#DockExe}"
Name: "{autoprograms}\{#AppName} Settings"; Filename: "{app}\{#SettingsExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#DockExe}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#SettingsExe}"; Parameters: "--autostart on"; Tasks: autostart; Flags: runhidden waituntilterminated
; Set either way on a fresh install, so the tick wins over settings left by
; an earlier install. Skipped on updates, where the task isn't offered.
Filename: "{app}\{#SettingsExe}"; Parameters: "--check-updates on"; Tasks: checkupdates; Check: not IsUpgrade; Flags: runhidden waituntilterminated
Filename: "{app}\{#SettingsExe}"; Parameters: "--check-updates off"; Tasks: not checkupdates; Check: not IsUpgrade; Flags: runhidden waituntilterminated
; No skipifsilent: a silent update should bring the dock back.
Filename: "{app}\{#DockExe}"; Description: "Start {#AppName} now"; Flags: postinstall nowait
; Only offered after a fresh install, unticked, and never on a silent update.
Filename: "{#KofiUrl}"; Description: "Support {#AppName} on Ko-fi"; Check: not IsUpgrade; Flags: postinstall shellexec nowait unchecked skipifsilent

[UninstallRun]
Filename: "{app}\{#SettingsExe}"; Parameters: "--autostart off"; RunOnceId: "RemoveAutostart"; Flags: runhidden waituntilterminated

[UninstallDelete]
; Left behind by the dock in portable mode or by an update check.
Type: files; Name: "{app}\update-notified.txt"

[Code]
const
  WM_CLOSE = $0010;

var
  Upgrading: Boolean;

{ Decided once at the start: by the time [Run] entries are checked, this
  install has registered itself, so a later look would always say "upgrade". }
function InitializeSetup: Boolean;
begin
  Upgrading := RegKeyExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#SetupSetting("AppId")}_is1');
  Result := True;
end;

function IsUpgrade: Boolean;
begin
  Result := Upgrading;
end;

{ Asks the dock and the settings window to close, the same as choosing
  Quit. True if either was open. }
function PostClose: Boolean;
var
  Dock, Settings: HWND;
begin
  Dock := FindWindowByClassName('DriftDockWindow');
  if Dock <> 0 then
    PostMessage(Dock, WM_CLOSE, 0, 0);
  Settings := FindWindowByWindowName('DriftDock Settings');
  if Settings <> 0 then
    PostMessage(Settings, WM_CLOSE, 0, 0);
  Result := (Dock <> 0) or (Settings <> 0);
end;

function AnyOpen: Boolean;
begin
  Result := (FindWindowByClassName('DriftDockWindow') <> 0) or
            (FindWindowByWindowName('DriftDock Settings') <> 0);
end;

{ Closes the dock and the settings window and waits up to 10 seconds for
  them to go. }
procedure CloseDriftDock;
var
  WasOpen: Boolean;
  Waited: Integer;
begin
  WasOpen := PostClose;
  Waited := 0;
  while AnyOpen and (Waited < 10000) do
  begin
    Sleep(100);
    Waited := Waited + 100;
  end;
  { Give the processes a moment to let go of their files. }
  if WasOpen then
    Sleep(500);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseDriftDock;
  Result := '';
end;

{ After a fresh install, the finish page says thanks and mentions Ko-fi
  (the tick box under it opens the page). Updates keep the usual text. }
procedure CurPageChanged(CurPageID: Integer);
var
  OldBottom, Shift: Integer;
begin
  if (CurPageID <> wpFinished) or Upgrading then
    Exit;
  WizardForm.FinishedHeadingLabel.Caption := 'Thanks for installing {#AppName}!';
  OldBottom := WizardForm.FinishedLabel.Top + WizardForm.FinishedLabel.Height;
  WizardForm.FinishedLabel.Caption :=
    '{#AppName} is free, open source. If it earns ' +
    'a spot on your desktop, a coffee helps keep it maintained: bug fixes, ' +
    'support for new Windows updates, and the features you ask for.' + #13#10 + #13#10 +
    'No pressure, and nothing is locked. The dock is yours either way.';
  WizardForm.AdjustLabelHeight(WizardForm.FinishedLabel);
  { Move the tick boxes down to make room, keeping their bottom edge. }
  Shift := WizardForm.FinishedLabel.Top + WizardForm.FinishedLabel.Height - OldBottom;
  WizardForm.RunList.Top := WizardForm.RunList.Top + Shift;
  WizardForm.RunList.Height := WizardForm.RunList.Height - Shift;
end;

function InitializeUninstall: Boolean;
begin
  CloseDriftDock;
  Result := True;
end;
