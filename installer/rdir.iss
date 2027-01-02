#ifndef AppVersion
  #define AppVersion "2.1.0"
#endif

#if Pos("-", AppVersion) > 0
  #define AppNumericVersion Copy(AppVersion, 1, Pos("-", AppVersion) - 1)
#else
  #define AppNumericVersion AppVersion
#endif

#ifndef AppTag
  #define AppTag "v" + AppVersion
#endif

#ifndef SourceDir
  #define SourceDir "..\target\release"
#endif

#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

[Setup]
AppId={{7B4E6A2C-9F31-4D8E-B5A2-6C1F94D2E8A1}
AppName=RDir
AppVersion={#AppVersion}
AppVerName=RDir {#AppVersion}
AppPublisher=Kings-Bilbil
AppPublisherURL=https://github.com/Kings-Bilbil/RDir
AppSupportURL=https://github.com/Kings-Bilbil/RDir/issues
AppUpdatesURL=https://github.com/Kings-Bilbil/RDir/releases
DefaultDirName={localappdata}\Programs\RDir
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
CloseApplicationsFilter=rdir.exe
RestartApplications=no
SetupIconFile=..\crates\rdir-app\rdir.ico
UninstallDisplayIcon={app}\rdir.exe
UninstallDisplayName=RDir
LicenseFile=..\LICENSE
VersionInfoVersion={#AppNumericVersion}.0
VersionInfoProductName=RDir
VersionInfoProductVersion={#AppNumericVersion}.0
VersionInfoCompany=Kings-Bilbil
VersionInfoDescription=RDir - Ultra-fast Pure-Rust File Explorer Setup
OutputDir={#OutputDir}
OutputBaseFilename=RDir-{#AppTag}-windows-x64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
DisableProgramGroupPage=yes
DisableWelcomePage=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "contextmenu"; Description: "Add ""Open in RDir"" to folder right-click menu (current user only)"; GroupDescription: "Windows Integration:"; Flags: unchecked

[Files]
Source: "{#SourceDir}\rdir.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\SECURITY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THREAT-MODEL.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\RDir"; Filename: "{app}\rdir.exe"
Name: "{autodesktop}\RDir"; Filename: "{app}\rdir.exe"; Tasks: desktopicon

[Registry]
; Strictly per-user (HKCU) optional "Open in RDir" menu — never modifies Win+E or default Explorer handlers.
Root: HKCU; Subkey: "Software\Classes\Directory\shell\OpenInRDir"; ValueType: string; ValueData: "Open in RDir"; Tasks: contextmenu; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Directory\shell\OpenInRDir"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\rdir.exe"",0"; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\shell\OpenInRDir\command"; ValueType: string; ValueData: """{app}\rdir.exe"" ""%1\."""; Tasks: contextmenu

Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\OpenInRDir"; ValueType: string; ValueData: "Open in RDir"; Tasks: contextmenu; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\OpenInRDir"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\rdir.exe"",0"; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\OpenInRDir\command"; ValueType: string; ValueData: """{app}\rdir.exe"" ""%V\."""; Tasks: contextmenu

[Run]
Filename: "{app}\rdir.exe"; Description: "{cm:LaunchProgram,RDir}"; Flags: nowait postinstall skipifsilent
