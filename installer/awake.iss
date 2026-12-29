; Per-user setup for Awake. Needs no administrator rights.
; Build it with scripts/package.ps1, which passes Version, Arch and Source.
#ifndef Version
  #define Version "0.0.0"
#endif
#ifndef Arch
  #define Arch "x64"
#endif
#ifndef Source
  #define Source "..\target\release"
#endif
; Tests use another name and id, so they never touch a real installation.
#ifndef AppName
  #define AppName "Awake"
#endif
#ifndef Guid
  #define Guid "6E0B7C52-3C0B-4B0E-9C39-8B1C5F0D7A41"
#endif

[Setup]
AppId={{{#Guid}}
AppName={#AppName}
AppVersion={#Version}
AppVerName={#AppName} {#Version}
AppPublisher=Awake contributors
VersionInfoVersion={#Version}
DefaultDirName={localappdata}\Programs\{#AppName}
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
MinVersion=10.0.22000
OutputDir=..\dist
OutputBaseFilename={#AppName}-{#Version}-{#Arch}-setup
LicenseFile=..\LICENSE
SetupIconFile=..\dist\awake.ico
UninstallDisplayIcon={app}\awake.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern dynamic
; Awake is asked to quit by PrepareToInstall and by the uninstaller.
CloseApplications=no
#ifdef Sign
; ISCC /DSign "/Ssign=signtool sign ... $f"
SignTool=sign
SignedUninstaller=yes
#endif

[Tasks]
Name: autostart; Description: "Start Awake with Windows"
Name: claudehooks; Description: "Connect Claude Code (adds hooks to its settings, after you approve the exact change)"; Check: ClaudeFound
Name: desktopicon; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "{#Source}\awake.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\THIRD-PARTY.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "installed.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\awake.exe"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\awake.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\awake.exe"; Parameters: "--enable-autostart"; Tasks: autostart; Flags: runhidden
Filename: "{app}\awake.exe"; Parameters: "--uninstall-cleanup"; Tasks: not autostart; Flags: runhidden
; Shows the approval window, so it cannot run in a silent setup.
Filename: "{app}\awake.exe"; Parameters: "--setup-hooks"; Tasks: claudehooks; StatusMsg: "Waiting for your answer about Claude Code..."; Flags: skipifsilent
Filename: "{app}\awake.exe"; Description: "Start Awake"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\awake.exe"; Parameters: "--quit"; RunOnceId: "Quit"; Flags: runhidden
Filename: "{app}\awake.exe"; Parameters: "--uninstall-cleanup"; RunOnceId: "Autostart"; Flags: runhidden

[Code]
{ The same folder that Awake uses. Claude Code creates it on its first start. }
function ClaudeFound(): Boolean;
var
  Dir: String;
begin
  Dir := GetEnv('CLAUDE_CONFIG_DIR');
  if Dir = '' then
    Dir := AddBackslash(GetEnv('USERPROFILE')) + '.claude';
  Result := DirExists(Dir);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Result := '';
  if FileExists(ExpandConstant('{app}\awake.exe')) then
    Exec(ExpandConstant('{app}\awake.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

{ Without the program, leftover hooks would fail on every Claude event. So
  they are removed first, with the same backup and checks as in the app. }
function InitializeUninstall(): Boolean;
var
  Code: Integer;
  Text: String;
begin
  Result := True;
  if (not Exec(ExpandConstant('{app}\awake.exe'), '--has-hooks', '', SW_HIDE, ewWaitUntilTerminated, Code))
    or (Code <> 0) then
    exit;
  Text := 'Awake added hooks to your Claude Code settings. Without Awake they no longer work.' + #13#10#13#10 +
    'Remove them now? The settings file is backed up first, and nothing else in it changes.' + #13#10#13#10 +
    'Choose Cancel to keep Awake installed.';
  case SuppressibleMsgBox(Text, mbConfirmation, MB_YESNOCANCEL, IDYES) of
    IDYES:
      if (not Exec(ExpandConstant('{app}\awake.exe'), '--remove-hooks', '', SW_HIDE, ewWaitUntilTerminated, Code))
        or (Code <> 0) then
        Result := SuppressibleMsgBox('The hooks could not be removed from every settings file.' + #13#10#13#10 +
          'Uninstall anyway? You can then delete the entries that contain --awake-claude-hook yourself.',
          mbError, MB_YESNO, IDYES) = IDYES;
    IDCANCEL:
      Result := False;
  end;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Data: String;
begin
  if Step <> usPostUninstall then
    exit;
  Data := ExpandConstant('{localappdata}\Awake');
  { A silent uninstall keeps the settings. }
  if DirExists(Data) and (SuppressibleMsgBox('Delete your Awake settings and log as well?',
    mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES) then
  begin
    DeleteFile(Data + '\config.json');
    DeleteFile(Data + '\config.bad.json');
    DeleteFile(Data + '\awake.log');
    RemoveDir(Data);
  end;
end;
