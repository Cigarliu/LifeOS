; Compile with build.ps1. Keep AppId and the user/install mode stable across releases.
#ifndef AppVersion
  #error AppVersion must come from build.ps1
#endif
#define InstanceMutex "Local\LifeOS.Rewind.4"

[Setup]
AppId=LifeOS.Rewind
AppName=LifeOS
AppVersion={#AppVersion}
AppPublisher=Cigarliu
AppPublisherURL=https://github.com/Cigarliu/LifeOS
AppSupportURL=https://github.com/Cigarliu/LifeOS/issues
AppUpdatesURL=https://github.com/Cigarliu/LifeOS/releases
AppCopyright=Copyright (c) 2026 Cigarliu and LifeOS contributors
VersionInfoCompany=Cigarliu
VersionInfoProductName=LifeOS
VersionInfoProductVersion={#ResourceVersion}
VersionInfoDescription=LifeOS {#AppVersion} Setup
VersionInfoCopyright=Copyright (c) 2026 Cigarliu and LifeOS contributors
VersionInfoVersion={#ResourceVersion}
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.26100
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\LifeOS
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableWelcomePage=yes
UsePreviousAppDir=yes
SetupIconFile=..\native\LifeOS.ico
UninstallDisplayIcon={app}\LifeOS.exe
UninstallDisplayName=LifeOS
WizardStyle=modern
OutputBaseFilename=LifeOS-{#AppVersion}-Setup-x64
Compression=lzma2
SolidCompression=yes
SetupMutex=Local\LifeOS.Rewind.Setup
AppMutex={#InstanceMutex}
CloseApplications=no
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
#if FileExists(AddBackslash(CompilerPath) + "Languages\ChineseSimplified.isl")
Name: "zhCN"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
#endif

[Files]
Source: "..\release\LifeOS.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\release\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\release\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\release\NOTICE.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\LifeOS Restore"; Filename: "{app}\LifeOS.exe"; Parameters: "--recover-archive"; WorkingDir: "{app}"
Name: "{userprograms}\LifeOS"; Filename: "{app}\LifeOS.exe"; WorkingDir: "{app}"

[Run]
Filename: "{app}\LifeOS.exe"; WorkingDir: "{app}"; Flags: nowait runascurrentuser; Check: UpdateRequested
Filename: "{app}\LifeOS.exe"; WorkingDir: "{app}"; Description: "{cm:LaunchProgram,LifeOS}"; Flags: nowait postinstall skipifsilent runascurrentuser; Check: ManualLaunch

[Code]
// Pascal Script supports constants at script scope only.
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  RunName = 'LifeOS.Rewind';

var
  LegacyUpgrade: Boolean;

// The 0.9.1 updater passes exactly these two flags and shows the wizard.
// Manual installations offer a checked launch box. Unattended deployments stay quiet.
procedure InitializeWizard;
var
  ExistingVersion: String;
  I: Integer;
  NoRestart, SkipPrompt: Boolean;
begin
  NoRestart := False;
  SkipPrompt := False;
  for I := 1 to ParamCount do begin
    if CompareText(ParamStr(I), '/NORESTART') = 0 then NoRestart := True;
    if CompareText(ParamStr(I), '/SP-') = 0 then SkipPrompt := True;
  end;
  LegacyUpgrade := (not WizardSilent) and NoRestart and SkipPrompt and
    RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\LifeOS.Rewind_is1', 'DisplayVersion', ExistingVersion) and
    (ExistingVersion = '0.9.1');
end;

function UpdateRequested: Boolean;
begin
  Result := LegacyUpgrade or (ExpandConstant('{param:LIFEOSUPDATE|0}') = '1');
end;

function ManualLaunch: Boolean;
begin
  Result := not UpdateRequested;
end;

// AppMutex covers setup and uninstall at startup. A portable copy might
// also have started while the user was reading the installation wizard.
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if CheckForMutexes('{#InstanceMutex}') then
    Result := 'Exit LifeOS from the system tray and try again.';
end;

// win/src/settings.rs registers exactly one quoted path on explicit opt-in.
// Preserve portable copies, Windows startup policy and all user archives.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Command: String;
begin
  if CurUninstallStep = usPostUninstall then
    if RegQueryStringValue(HKCU, RunKey, RunName, Command) then
      if CompareText(Command, '"' + ExpandConstant('{app}\LifeOS.exe') + '"') = 0 then
        RegDeleteValue(HKCU, RunKey, RunName);
end;
