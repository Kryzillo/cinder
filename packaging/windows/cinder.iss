; Cinder's Windows installer (Inno Setup 6). Per-user: no administrator rights, installs to
; %LOCALAPPDATA%\Programs\Cinder. Build with packaging\windows\package.ps1.

#define AppVersion GetEnv("CINDER_VERSION")
#if AppVersion == ""
  #define AppVersion "0.0.0-dev"
#endif
; the numbers of it alone, for the version details
#define Numbers Pos("-", AppVersion) > 0 ? Copy(AppVersion, 1, Pos("-", AppVersion) - 1) : AppVersion
; a folder with the signed uninstaller (package.ps1 -ToSign first puts the unsigned one there)
#define Uninstaller GetEnv("CINDER_UNINSTALLER")

[Setup]
AppId={{6E2D7C3A-58B1-4B7E-9C0F-3A1D2B4C5E6F}
AppName=Cinder
AppVersion={#AppVersion}
AppVerName=Cinder {#AppVersion}
AppPublisher=Cinder contributors
DefaultDirName={localappdata}\Programs\Cinder
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir=..\..\dist
OutputBaseFilename=Cinder-{#AppVersion}-Setup-x64
SetupIconFile=..\..\assets\cinder.ico
VersionInfoVersion={#Numbers}
VersionInfoProductTextVersion={#AppVersion}
#if Uninstaller != ""
SignedUninstaller=yes
SignedUninstallerDir={#Uninstaller}
#endif
UninstallDisplayIcon={app}\cinder.exe
UninstallDisplayName=Cinder
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
; tells Explorer to refresh icons, so an upgrade's new logo replaces the cached one on the taskbar and Start
ChangesAssociations=yes
RestartApplications=no

[Tasks]
Name: "autostart"; Description: "Open Cinder when I sign in"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\..\dist\windows\cinder.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"
Source: "..\..\assets\fonts\Geist-LICENSE.txt"; DestDir: "{app}"
Source: "..\..\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"

[UninstallDelete]
; logs, crash reports and downloaded covers; settings in %APPDATA%\Cinder stay for a reinstall
Type: filesandordirs; Name: "{localappdata}\Cinder"

[Icons]
; the id matches the app's, so Windows shows notifications under Cinder's name and groups its taskbar button
Name: "{userprograms}\Cinder"; Filename: "{app}\cinder.exe"; AppUserModelID: "io.github.cinder_app.Cinder"
Name: "{userdesktop}\Cinder"; Filename: "{app}\cinder.exe"; AppUserModelID: "io.github.cinder_app.Cinder"; Tasks: desktopicon
; for when the window won't open: draws in software and leaves out graphics driver add-ons
Name: "{userprograms}\Cinder (safe mode)"; Filename: "{app}\cinder.exe"; Parameters: "--safe-mode"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Cinder"; ValueData: """{app}\cinder.exe"""; Tasks: autostart

[Run]
Filename: "{app}\cinder.exe"; Description: "{cm:LaunchProgram,Cinder}"; Flags: nowait postinstall skipifsilent

[Code]
// Stops only this installation's Cinder (not other programs or portable copies named cinder.exe). Windows' own
// app closing can't: Cinder's window library ignores the shutdown message it sends.
procedure StopCinder;
var
  Exe: String;
  Code: Integer;
begin
  Exe := ExpandConstant('{app}\cinder.exe');
  StringChangeEx(Exe, '''', '''''', True); { ' doubled for PowerShell's single quotes }
  Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -NonInteractive -Command "Get-Process cinder -ErrorAction SilentlyContinue | Where-Object Path -eq ''' + Exe + ''' | Stop-Process -Force"',
    '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

// Windows' permission prompt shows a program's file name, and Inno Setup always calls its uninstaller unins000.exe.
// Cinder's is renamed once it's in place, and gets its old name back before an update, which looks for it to add to its
// list. The .dat beside it, and the .msg of a signed one, go by the same name. A failed rename leaves a working uninstaller under one name or the other.
const
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6E2D7C3A-58B1-4B7E-9C0F-3A1D2B4C5E6F}_is1';

procedure RenameUninstaller(OldName, NewName: String);
var
  Dir: String;
begin
  Dir := ExpandConstant('{app}\');
  if not (FileExists(Dir + OldName + '.exe') and FileExists(Dir + OldName + '.dat')) then
    Exit;
  DeleteFile(Dir + NewName + '.exe');
  DeleteFile(Dir + NewName + '.dat');
  if not RenameFile(Dir + OldName + '.dat', Dir + NewName + '.dat') then
    Exit;
  if not RenameFile(Dir + OldName + '.exe', Dir + NewName + '.exe') then
  begin
    RenameFile(Dir + NewName + '.dat', Dir + OldName + '.dat');
    Exit;
  end;
  DeleteFile(Dir + NewName + '.msg');
  RenameFile(Dir + OldName + '.msg', Dir + NewName + '.msg');
  RegWriteStringValue(HKEY_CURRENT_USER, UninstallKey, 'UninstallString', '"' + Dir + NewName + '.exe"');
  RegWriteStringValue(HKEY_CURRENT_USER, UninstallKey, 'QuietUninstallString', '"' + Dir + NewName + '.exe" /SILENT');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    RenameUninstaller('unins000', 'uninstall');
end;

// an update over a running Cinder (it opens at sign-in)
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopCinder;
  RenameUninstaller('uninstall', 'unins000');
  Result := '';
end;

// puts the power plan's processor settings back as Cinder found them (the Processor tab's limits) and an AMD card
// that Cinder tuned back to AMD's defaults, and also removes "Open at login", which may have been turned on from
// inside the app, and NVIDIA tuning's background task, which lives in Program Files (so Windows asks for permission;
// saying no leaves it, see TESTING.md), unless it's there for another Windows account's Cinder. The hardware service
// (Program Files\Cinder\Hardware) goes the same way, through the app's --hw-remove and a permission prompt of its
// own; it serves every account, so there's no asking whose it is. --fps-undo asks the same way for the permission to
// count frames, when this account has it. PawnIO itself stays: the user installed it.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Code: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    StopCinder;
    Exec(ExpandConstant('{app}\cinder.exe'), '--cpu-restore', '', SW_HIDE, ewWaitUntilTerminated, Code);
    Exec(ExpandConstant('{app}\cinder.exe'), '--amd-restore', '', SW_HIDE, ewWaitUntilTerminated, Code);
    Exec(ExpandConstant('{app}\cinder.exe'), '--fps-undo', '', SW_HIDE, ewWaitUntilTerminated, Code);
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Cinder');
    if FileExists(ExpandConstant('{commonpf64}\Cinder\NVIDIA\cinder.exe')) then
      if Exec(ExpandConstant('{app}\cinder.exe'), '--nvidia-mine', '', SW_HIDE, ewWaitUntilTerminated, Code) then
        if Code = 0 then
          ShellExec('runas', ExpandConstant('{app}\cinder.exe'), '--nvidia-remove', '', SW_HIDE, ewWaitUntilTerminated, Code);
    if FileExists(ExpandConstant('{commonpf64}\Cinder\Hardware\cinder.exe')) then
      if ShellExec('runas', ExpandConstant('{app}\cinder.exe'), '--hw-remove', '', SW_HIDE, ewWaitUntilTerminated, Code) then
        // (not a suppressible one: Cinder's own Uninstall button starts this with /SUPPRESSMSGBOXES)
        if Code = 19 then
          MsgBox('The motherboard did not take a case fan back. Restart the PC now to put it back on the motherboard''s control.', mbError, MB_OK);
  end;
end;
