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
; not for a silent run, which is an update from inside Cinder (Ticked, below)
Name: "fps"; Description: "Show frame rates (FPS) in games"; GroupDescription: "Extras (Windows asks for permission once):"
Name: "hw"; Description: "Show processor temperature and power (installs PawnIO, the signed driver that reads them)"; GroupDescription: "Extras (Windows asks for permission once):"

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

// PawnIO's installer, from its author's releases. src/extras.rs checks the same SHA-256 again before it runs it.
const
  DriverUrl = 'https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe';
  DriverSha = '1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032';

var
  DownloadPage: TDownloadWizardPage;
  NoDriver: Boolean;

function Ticked(Task: String): Boolean;
begin
  Result := not WizardSilent and WizardIsTaskSelected(Task);
end;

// PawnIO as new as Cinder needs it is on this PC already
function HasDriver: Boolean;
var
  Text: String;
  Version, Needed: Int64;
begin
  Result := RegQueryStringValue(HKLM64, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO', 'DisplayVersion', Text)
    and StrToVersion(Text, Version) and StrToVersion('2.2.0.0', Needed) and (ComparePackedVersion(Version, Needed) >= 0);
end;

procedure InitializeWizard;
begin
  DownloadPage := CreateDownloadPage('Downloading PawnIO', 'The driver comes from its author''s page on GitHub.', nil);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (CurPageID <> wpReady) or not Ticked('hw') then
    Exit;
  NoDriver := False;
  if HasDriver then
    Exit;
  DownloadPage.Clear;
  DownloadPage.Add(DriverUrl, 'PawnIO_setup.exe', DriverSha);
  DownloadPage.Show;
  try
    try
      DownloadPage.Download;
    except
      NoDriver := True;
      Log('PawnIO: ' + GetExceptionMessage);
      MsgBox('PawnIO couldn''t be downloaded, so Cinder is installed without it. You can add it later in Cinder, under Settings > Hardware sensors.', mbInformation, MB_OK);
    end;
  finally
    DownloadPage.Hide;
  end;
end;

// The ticked extras: Cinder leaves out what is there already and asks Windows once for the rest
procedure SetUpExtras;
var
  Args, Said: String;
  Code: Integer;
begin
  Args := '';
  if Ticked('fps') then
    Args := Args + ' fps';
  if Ticked('hw') and not NoDriver then
  begin
    Args := Args + ' hw';
    if FileExists(ExpandConstant('{tmp}\PawnIO_setup.exe')) then
      Args := Args + ' "' + ExpandConstant('{tmp}\PawnIO_setup.exe') + '"';
  end;
  if Args = '' then
    Exit;
  WizardForm.StatusLabel.Caption := 'Setting up the extras...';
  if not Exec(ExpandConstant('{app}\cinder.exe'), '--setup-extras' + Args, '', SW_SHOWNORMAL, ewWaitUntilTerminated, Code) then
    Exit;
  // 1223: the user said no at Windows' prompt
  if (Code = 0) or (Code = 1223) then
    Exit;
  Said := '';
  if Code and 1 <> 0 then
    Said := Said + 'Frame rates couldn''t be turned on. You can turn them on in Cinder, under Games > Sessions.' + #13#10;
  if Code and 2 <> 0 then
    Said := Said + 'PawnIO couldn''t be installed. You can add it in Cinder, under Settings > Hardware sensors.' + #13#10;
  if Code and 4 <> 0 then
    Said := Said + 'Cinder''s hardware service couldn''t be set up. You can set it up in Cinder, under Settings > Hardware sensors.' + #13#10;
  if Code and 8 <> 0 then
    Said := Said + 'Restart the PC to finish installing PawnIO.' + #13#10;
  if (Said = '') or (Code < 0) or (Code > 15) then
    Said := 'The extras couldn''t be set up (code ' + IntToStr(Code) + '). You can set them up in Cinder.';
  MsgBox(Said, mbInformation, MB_OK);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    RenameUninstaller('unins000', 'uninstall');
    SetUpExtras;
  end;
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
// count frames, when this account has it. PawnIO itself stays: other programs may use it, and it has its own uninstaller.
// PawnIO may have come with Cinder's setup program, but other programs can use it: the user decides. Not asked when a
// script uninstalls silently; Cinder's own Uninstall button does too, and adds /PAWNIO=ask.
procedure OfferDriverRemoval;
var
  Exe: String;
  Code: Integer;
begin
  Exe := ExpandConstant('{commonpf64}\PawnIO\uninstall.exe');
  if UninstallSilent and (ExpandConstant('{param:PAWNIO|}') <> 'ask') then
    Exit;
  // (a hardware service that is still there uses it)
  if not FileExists(Exe) or FileExists(ExpandConstant('{commonpf64}\Cinder\Hardware\cinder.exe')) then
    Exit;
  if MsgBox('Remove PawnIO too?' + #13#10#13#10 + 'It''s the driver that read this PC''s sensors for Cinder. Keep it if you use another monitoring or fan control program: some of them need it.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) <> IDYES then
    Exit;
  // (not from its own folder, which is what '' means: it couldn't delete that then)
  if not ShellExec('runas', Exe, '-uninstall -silent', ExpandConstant('{win}'), SW_HIDE, ewWaitUntilTerminated, Code) then
  begin
    if Code = 1223 then { the user said no to Windows }
      Exit;
  end
  else if (Code = 0) or (Code = 3010) then
    Exit;
  MsgBox('PawnIO couldn''t be removed (code ' + IntToStr(Code) + '). You can remove it in Windows'' Settings > Apps > Installed apps.', mbError, MB_OK);
end;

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
    OfferDriverRemoval;
  end;
end;
