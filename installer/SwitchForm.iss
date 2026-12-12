; SwitchForm, installed for the current user (no administrator rights), so it can update itself silently.
; The AppId below is permanent: a different one would install a second copy instead of updating this one.
#define AppName "SwitchForm"
#define ExeName "SwitchForm.exe"
#ifndef AppVersion
#define AppVersion "0.0.0.0"
#endif
#ifndef SourceExe
#define SourceExe "..\target\release\SwitchForm.exe"
#endif
#ifndef OutputDir
#define OutputDir "..\artifacts"
#endif

[Setup]
AppId={{A4992581-6F82-4E6B-800E-F061D9C86D48}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=rockenrooster
AppPublisherURL=https://github.com/rockenrooster/SwitchForm
AppSupportURL=https://github.com/rockenrooster/SwitchForm/issues
AppUpdatesURL=https://github.com/rockenrooster/SwitchForm/releases
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableDirPage=auto
OutputDir={#OutputDir}
OutputBaseFilename=SwitchForm-Setup
SetupIconFile=..\assets\SwitchForm.ico
UninstallDisplayIcon={app}\{#ExeName}
UninstallDisplayName={#AppName}
LicenseFile=..\LICENSE
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
CloseApplications=yes
CloseApplicationsFilter={#ExeName}
RestartApplications=no
VersionInfoVersion={#AppVersion}
VersionInfoCompany=rockenrooster
VersionInfoDescription={#AppName} Setup
VersionInfoProductName={#AppName}
VersionInfoProductVersion={#AppVersion}

[Tasks]
Name: "startup"; Description: "Start {#AppName} when I sign in to Windows"; GroupDescription: "Start-up:"

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#ExeName}"

[Registry]
; Start with Windows: only set on a first install, so an update never turns back on what the user turned off in
; SwitchForm's settings (which edit this same value).
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#AppName}"; \
    ValueData: """{app}\{#ExeName}"" --autostart"; Tasks: startup; Check: IsFirstInstall

[Run]
Filename: "{app}\{#ExeName}"; Description: "Start {#AppName} now"; Flags: nowait postinstall skipifsilent
; After a silent update: back in the tray, with a pop-up saying it was updated. A silent first install starts it
; quietly.
Filename: "{app}\{#ExeName}"; Parameters: "--updated"; Flags: nowait skipifnotsilent; Check: IsUpdate
Filename: "{app}\{#ExeName}"; Parameters: "--autostart"; Flags: nowait skipifnotsilent; Check: IsFirstInstall

[UninstallRun]
; Close a running copy first (--quit waits until it has exited).
Filename: "{app}\{#ExeName}"; Parameters: "--quit"; Flags: runhidden waituntilterminated; RunOnceId: "QuitSwitchForm"

[UninstallDelete]
Type: filesandordirs; Name: "{userappdata}\{#AppName}\Updates"

[Code]
var
  WasInstalled: Boolean;

// Read before anything is installed: by the time [Run] runs, this install has registered itself too.
function InitializeSetup: Boolean;
begin
  WasInstalled := RegKeyExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{A4992581-6F82-4E6B-800E-F061D9C86D48}_is1');
  Result := True;
end;

function IsFirstInstall: Boolean;
begin
  Result := not WasInstalled;
end;

function IsUpdate: Boolean;
begin
  Result := WasInstalled;
end;

// Settings (%APPDATA%\SwitchForm) stay; only the start-up entry, which points at the removed exe, goes.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
  begin
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', '{#AppName}');
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run', '{#AppName}');
  end;
end;
