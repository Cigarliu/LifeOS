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
UsePreviousTasks=yes
ChangesEnvironment=yes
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

[CustomMessages]
en.UserPath=Add LifeOS to PATH for the current user (new terminals only)
#if FileExists(AddBackslash(CompilerPath) + "Languages\ChineseSimplified.isl")
zhCN.UserPath=添加到当前用户 PATH（新打开的终端生效）
#endif

[Tasks]
Name: "userpath"; Description: "{cm:UserPath}"; Flags: unchecked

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
  UserEnv = 'Environment';
  MachineEnv = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';
  OwnerKey = 'Software\LifeOS.Rewind';
  OwnerName = 'SetupPath';
  UpgradeEvent = 'Local\LifeOS.MCP.Upgrade.1';

var
  LegacyUpgrade: Boolean;
  UpgradeHandle: THandle;

function WinCreateEvent(Attrs: THandle; Manual, Initial: Integer; Name: String): THandle;
  external 'CreateEventW@kernel32.dll stdcall';
function WinSetEvent(Handle: THandle): Integer;
  external 'SetEvent@kernel32.dll stdcall';
function WinResetEvent(Handle: THandle): Integer;
  external 'ResetEvent@kernel32.dll stdcall';
function WinCloseHandle(Handle: THandle): Integer;
  external 'CloseHandle@kernel32.dll stdcall';
function WinRegGetValue(Root: THandle; Key, Name: String; Flags: Cardinal;
  var Kind: Cardinal; Data: String; var Size: Cardinal): Integer;
  external 'RegGetValueW@advapi32.dll stdcall';
function WinExpand(Source, Dest: String; Size: Cardinal): Cardinal;
  external 'ExpandEnvironmentStringsW@kernel32.dll stdcall';

// Stdio clients can keep the installed image mapped even after the tray exits.
// Signal only after the user commits. Never terminate processes by name.
procedure EndUpgrade;
begin
  if UpgradeHandle <> 0 then begin
    WinResetEvent(UpgradeHandle);
    WinCloseHandle(UpgradeHandle);
    UpgradeHandle := 0;
  end;
end;

function BeginUpgrade: Boolean;
var
  Exe: String;
  Probe: TFileStream;
  I: Integer;
begin
  Exe := ExpandConstant('{app}\LifeOS.exe');
  Result := not FileExists(Exe);
  if Result then exit;
  if UpgradeHandle = 0 then
    UpgradeHandle := WinCreateEvent(0, 1, 0, UpgradeEvent);
  if (UpgradeHandle = 0) or (WinSetEvent(UpgradeHandle) = 0) then exit;
  for I := 1 to 75 do begin
    try
      // fmOpenWrite | fmShareDenyNone. Open an existing image, never truncate.
      Probe := TFileStream.Create(Exe, $0041);
      Probe.Free;
      Result := True;
      exit;
    except
      Sleep(40);
    end;
  end;
end;

procedure DeinitializeSetup;
begin
  EndUpgrade;
end;

procedure DeinitializeUninstall;
begin
  EndUpgrade;
end;

// Read type and raw data together. RRF_NOEXPAND keeps %variables% verbatim.
// Kind 0 means no Path value. Refuse unsupported types or malformed strings.
function ReadPath(Root: THandle; Key: String; var Raw: String; var Kind: Cardinal): Boolean;
var
  Size: Cardinal;
  Status: Integer;
begin
  Result := False;
  SetLength(Raw, 32768);
  Size := 65536;
  Status := WinRegGetValue(Root, Key, 'Path', $10000006, Kind, Raw, Size);
  if Status = 2 then begin
    Kind := 0;
    Raw := '';
  end else begin
    if (Status <> 0) or (Size < 2) or (Size > 65536) or (Size mod 2 <> 0) then exit;
    if Raw[Size div 2] <> #0 then exit;
    SetLength(Raw, Size div 2 - 1);
    if Pos(#0, Raw) <> 0 then exit;
  end;
  Result := True;
end;

function PathName(Entry: String): String;
var
  Expanded: String;
  N: Cardinal;
begin
  Result := RemoveQuotes(Trim(Entry));
  if Pos('%', Result) <> 0 then begin
    SetLength(Expanded, 32768);
    N := WinExpand(Result, Expanded, 32768);
    if (N > 0) and (N <= 32768) then Result := Copy(Expanded, 1, N - 1);
  end;
  StringChangeEx(Result, '/', '\', True);
  Result := RemoveBackslashUnlessRoot(Result);
end;

// Match entire tokens. Compare normalized spellings only when detecting an
// existing entry. Removal always requires exactly the text written by setup.
function PathIndex(Raw, Target: String; Exact: Boolean): Integer;
var
  I, First: Integer;
  Entry: String;
  Quoted: Boolean;
begin
  Result := 0;
  First := 1;
  Quoted := False;
  Raw := Raw + ';';
  for I := 1 to Length(Raw) do begin
    if Raw[I] = '"' then Quoted := not Quoted;
    if (Raw[I] = ';') and not Quoted then begin
      Entry := Copy(Raw, First, I - First);
      if (Exact and (Entry = Target)) or
        ((not Exact) and (CompareText(PathName(Entry), Target) = 0)) then begin
        Result := First;
        exit;
      end;
      First := I + 1;
    end;
  end;
  if Quoted then Result := -1;
end;

function WritePath(OldValue, NewValue: String; Kind: Cardinal; RemoveValue: Boolean): Boolean;
var
  Current: String;
  Actual: Cardinal;
begin
  Result := False;
  if Length(NewValue) > 32767 then exit;
  // Do not replace another installer's concurrent edit with an old snapshot.
  if not ReadPath(HKCU, UserEnv, Current, Actual) then exit;
  if (Current <> OldValue) or (Actual <> Kind) then exit;
  if RemoveValue then Result := RegDeleteValue(HKCU, UserEnv, 'Path')
  else if Kind = 1 then Result := RegWriteStringValue(HKCU, UserEnv, 'Path', NewValue)
  else Result := RegWriteExpandStringValue(HKCU, UserEnv, 'Path', NewValue);
end;

procedure ForgetPath;
begin
  RegDeleteValue(HKCU, OwnerKey, OwnerName);
  RegDeleteKeyIfEmpty(HKCU, OwnerKey);
end;

procedure ConfigurePath(Selected: Boolean);
var
  Target, Marker, OldValue, NewValue, SystemValue: String;
  Kind, SystemKind: Cardinal;
  TokenPos: Integer;
  Owned: Boolean;
begin
  Target := ExpandConstant('{app}');
  if (Pos(';', Target) <> 0) or (Pos('%', Target) <> 0) then exit;
  // Remember only the inserted token, whether Path existed and whether we
  // supplied its separator. Never save a copy of the user's entire PATH.
  Marker := '';
  Owned := RegQueryStringValue(HKCU, OwnerKey, OwnerName, Marker);
  if Owned then begin
    if Copy(Marker, 3, Length(Marker)) <> Target then exit;
    if (Pos(Marker[1], '012') = 0) or (Pos(Marker[2], ';-') = 0) then exit;
  end;
  if (not Selected) and (not Owned) then exit;
  if not ReadPath(HKCU, UserEnv, OldValue, Kind) then exit;
  if Owned then begin
    TokenPos := PathIndex(OldValue, Target, True);
    if TokenPos < 0 then exit;
    if TokenPos > 0 then begin
      if Selected then exit;
      NewValue := OldValue;
      Delete(NewValue, TokenPos, Length(Target));
      if (TokenPos > 1) and (Marker[2] = ';') then Delete(NewValue, TokenPos - 1, 1)
      else if TokenPos <= Length(NewValue) then Delete(NewValue, TokenPos, 1);
      if not WritePath(OldValue, NewValue, Kind, (Marker[1] = '0') and (NewValue = '')) then exit;
    end;
    ForgetPath;
  end;
  if not Selected then exit;
  if PathIndex(OldValue, Target, False) <> 0 then exit;
  if not ReadPath(HKLM, MachineEnv, SystemValue, SystemKind) then exit;
  if PathIndex(SystemValue, Target, False) <> 0 then exit;
  NewValue := OldValue;
  Marker := IntToStr(Kind);
  if (OldValue <> '') and (Copy(OldValue, Length(OldValue), 1) <> ';') then begin
    NewValue := OldValue + ';';
    Marker := Marker + ';';
  end else Marker := Marker + '-';
  if not RegWriteStringValue(HKCU, OwnerKey, OwnerName, Marker + Target) then exit;
  if not WritePath(OldValue, NewValue + Target, Kind, False) then ForgetPath;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then begin
    EndUpgrade;
    ConfigurePath(WizardIsTaskSelected('userpath'));
  end;
end;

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
    Result := 'Exit LifeOS from the system tray and try again.'
  else if not BeginUpgrade then begin
    EndUpgrade;
    Result := 'Close LifeOS and its AI clients, then try again.';
  end;
end;

// win/src/settings.rs registers exactly one quoted path on explicit opt-in.
// Preserve portable copies, Windows startup policy and all user archives.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Command: String;
begin
  if CurUninstallStep = usUninstall then
    if not BeginUpgrade then Log('Could not release the LifeOS image before uninstall.');
  if CurUninstallStep = usPostUninstall then begin
    ConfigurePath(False);
    if RegQueryStringValue(HKCU, RunKey, RunName, Command) then
      if CompareText(Command, '"' + ExpandConstant('{app}\LifeOS.exe') + '"') = 0 then
        RegDeleteValue(HKCU, RunKey, RunName);
  end;
end;
