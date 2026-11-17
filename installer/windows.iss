; Compile through scripts/build-windows.py. A stable AppId enables in-place upgrades.
#ifndef AppVersion
  #error AppVersion is required
#endif
#ifndef SourceDir
  #error SourceDir is required
#endif
#ifndef OutputDir
  #error OutputDir is required
#endif
#ifdef TestBuild
  #define Product "BoringTorrentInstallerQA"
  #define ProductId "BoringTorrentInstallerQA"
#else
  #define Product "BoringTorrent"
  #define ProductId "BoringTorrent.Desktop"
#endif
#define ExeName "BoringTorrent.exe"
#define AppKey "Software\" + Product
#define ClassesKey "Software\Classes\"

[Setup]
AppId={#ProductId}
AppName={#Product}
AppVersion={#AppVersion}
AppVerName={#Product} {#AppVersion}
AppPublisher=BoringTorrent
VersionInfoVersion={#AppVersion}.0
VersionInfoDescription=BoringTorrent Windows Installer
DefaultDirName={localappdata}\Programs\{#Product}
DefaultGroupName={#Product}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
DisableProgramGroupPage=yes
DisableDirPage=auto
UsePreviousAppDir=yes
UsePreviousTasks=yes
UninstallDisplayIcon={app}\{#ExeName}
UninstallDisplayName={#Product}
UninstallFilesDir={app}\uninstall
AppMutex=Local\BoringTorrent.Desktop.Running
SetupMutex=Local\BoringTorrent.Setup
CloseApplications=no
RestartApplications=no
RestartIfNeededByRun=no
ChangesAssociations=yes
WizardStyle=modern
WizardSizePercent=110
SetupIconFile=..\desktop\assets\branding\boringTorrent.ico
Compression=lzma2/ultra64
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename={#Product}-{#AppVersion}-windows-x64-setup
InfoBeforeFile=windows-info.txt
#ifdef SigningCommand
SignTool=release
SignedUninstaller=yes
#endif

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
russian.DesktopShortcut=Создать ярлык на рабочем столе
english.DesktopShortcut=Create a desktop shortcut
russian.Autostart=Запускать BoringTorrent при входе в Windows
english.Autostart=Start BoringTorrent when I sign in to Windows
russian.DefaultApps=Выбрать BoringTorrent для .torrent и magnet в настройках Windows
english.DefaultApps=Choose BoringTorrent for .torrent and magnet in Windows Settings
russian.Launch=Запустить BoringTorrent
english.Launch=Launch BoringTorrent
russian.NewerInstalled=Уже установлена более новая версия BoringTorrent. Установка старой версии отменена.
english.NewerInstalled=A newer version of BoringTorrent is installed. Downgrading is not supported.

[Tasks]
Name: "desktopicon"; Description: "{cm:DesktopShortcut}"; Flags: unchecked
Name: "autostart"; Description: "{cm:Autostart}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\{#ExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\Windows-help.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\Third-party-notices.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\{#Product}"; Filename: "{app}\{#ExeName}"; WorkingDir: "{app}"; AppUserModelID: "app.boringtorrent.desktop"
Name: "{userdesktop}\{#Product}"; Filename: "{app}\{#ExeName}"; WorkingDir: "{app}"; Tasks: desktopicon; AppUserModelID: "app.boringtorrent.desktop"

[InstallDelete]
Type: files; Name: "{userdesktop}\{#Product}.lnk"; Tasks: not desktopicon

[Registry]
; Register available handlers; Windows alone owns the user's default choice.
Root: HKCU; Subkey: "{#ClassesKey}{#Product}.Torrent"; ValueType: string; ValueData: "BitTorrent file"
Root: HKCU; Subkey: "{#ClassesKey}{#Product}.Torrent\DefaultIcon"; ValueType: string; ValueData: """{app}\{#ExeName}"",-2"
Root: HKCU; Subkey: "{#ClassesKey}{#Product}.Torrent\shell\open\command"; ValueType: string; ValueData: """{app}\{#ExeName}"" ""%1"""
Root: HKCU; Subkey: "{#ClassesKey}.torrent\OpenWithProgids"; ValueType: string; ValueName: "{#Product}.Torrent"; ValueData: ""
Root: HKCU; Subkey: "{#ClassesKey}{#Product}.Magnet"; ValueType: string; ValueData: "Magnet link"
Root: HKCU; Subkey: "{#ClassesKey}{#Product}.Magnet"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "{#ClassesKey}{#Product}.Magnet\DefaultIcon"; ValueType: string; ValueData: """{app}\{#ExeName}"",-1"
Root: HKCU; Subkey: "{#ClassesKey}{#Product}.Magnet\shell\open\command"; ValueType: string; ValueData: """{app}\{#ExeName}"" ""%1"""
Root: HKCU; Subkey: "{#ClassesKey}Applications\{#Product}.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "BoringTorrent"
Root: HKCU; Subkey: "{#ClassesKey}Applications\{#Product}.exe\DefaultIcon"; ValueType: string; ValueData: """{app}\{#ExeName}"",-2"
Root: HKCU; Subkey: "{#ClassesKey}Applications\{#Product}.exe\SupportedTypes"; ValueType: string; ValueName: ".torrent"; ValueData: ""
Root: HKCU; Subkey: "{#ClassesKey}Applications\{#Product}.exe\shell\open\command"; ValueType: string; ValueData: """{app}\{#ExeName}"" ""%1"""
Root: HKCU; Subkey: "{#AppKey}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "BoringTorrent"
Root: HKCU; Subkey: "{#AppKey}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "BitTorrent client"
Root: HKCU; Subkey: "{#AppKey}\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: """{app}\{#ExeName}"",-1"
Root: HKCU; Subkey: "{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".torrent"; ValueData: "{#Product}.Torrent"
Root: HKCU; Subkey: "{#AppKey}\Capabilities\URLAssociations"; ValueType: string; ValueName: "magnet"; ValueData: "{#Product}.Magnet"
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#Product}"; ValueData: "{#AppKey}\Capabilities"
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#Product}"; ValueData: """{app}\{#ExeName}"""; Tasks: autostart

[Run]
Filename: "ms-settings:defaultapps?registeredAppUser={#Product}"; Description: "{cm:DefaultApps}"; Flags: shellexec postinstall skipifsilent unchecked
Filename: "{app}\{#ExeName}"; Description: "{cm:Launch}"; Flags: nowait postinstall skipifsilent

[Code]
function InitializeSetup(): Boolean;
var
  Installed: String;
  InstalledVersion, PackageVersion: Int64;
begin
  Result := True;
  if RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#ProductId}_is1', 'DisplayVersion', Installed) then
    if StrToVersion(Installed, InstalledVersion) and StrToVersion('{#AppVersion}', PackageVersion) then
      if ComparePackedVersion(InstalledVersion, PackageVersion) > 0 then begin
        SuppressibleMsgBox(CustomMessage('NewerInstalled'), mbError, MB_OK, IDOK);
        Result := False;
      end;
end;

procedure RemoveOwnedKey(const Key: String);
var
  Command: String;
begin
  if RegQueryStringValue(HKCU, Key + '\shell\open\command', '', Command) then
    if CompareText(Command, ExpandConstant('"{app}\{#ExeName}" "%1"')) = 0 then
      RegDeleteKeyIncludingSubkeys(HKCU, Key);
end;

procedure RemoveOwnedAutostart();
var
  Command: String;
begin
  if RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', '{#Product}', Command) then
    if CompareText(Command, ExpandConstant('"{app}\{#ExeName}"')) = 0 then
      RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', '{#Product}');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and not WizardIsTaskSelected('autostart') then
    RemoveOwnedAutostart();
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Icon, Registered: String;
begin
  if CurUninstallStep <> usUninstall then Exit;
  RemoveOwnedAutostart();
  RemoveOwnedKey('{#ClassesKey}{#Product}.Torrent');
  RemoveOwnedKey('{#ClassesKey}{#Product}.Magnet');
  RemoveOwnedKey('{#ClassesKey}Applications\{#Product}.exe');
  if not RegKeyExists(HKCU, '{#ClassesKey}{#Product}.Torrent') then
    RegDeleteValue(HKCU, '{#ClassesKey}.torrent\OpenWithProgids', '{#Product}.Torrent');
  if RegQueryStringValue(HKCU, '{#AppKey}\Capabilities', 'ApplicationIcon', Icon) then
    if CompareText(Icon, ExpandConstant('"{app}\{#ExeName}",-1')) = 0 then begin
      RegDeleteKeyIncludingSubkeys(HKCU, '{#AppKey}\Capabilities');
      RegDeleteKeyIfEmpty(HKCU, '{#AppKey}');
      if RegQueryStringValue(HKCU, 'Software\RegisteredApplications', '{#Product}', Registered) then
        if Registered = '{#AppKey}\Capabilities' then
          RegDeleteValue(HKCU, 'Software\RegisteredApplications', '{#Product}');
    end;
  { Never delete UserChoice, the user's library, downloads or arbitrary app files. }
end;
