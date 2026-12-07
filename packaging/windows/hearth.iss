; Per-user install: no administrator rights, no token/config deletion on uninstall.
; The workflow passes /DAppVersion=<version>; the default matches the workspace version.
#ifndef AppVersion
#define AppVersion "0.1.0"
#endif
[Setup]
AppId={{78A03928-8A6C-4A01-8FC1-86FD72181D79}
AppName=Hearth
AppVersion={#AppVersion}
AppPublisher=Hearth contributors
DefaultDirName={localappdata}\Programs\Hearth
DefaultGroupName=Hearth
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\installer-output
OutputBaseFilename=Hearth-Setup-{#AppVersion}-windows-x64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\hearth.exe
LicenseFile=..\..\LICENSE
[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked
[Files]
Source: "..\..\dist\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
[Icons]
; An explicit working directory keeps every child process (the sign-in helper, the game)
; independent of whatever directory Windows would otherwise inherit.
Name: "{group}\Hearth"; Filename: "{app}\hearth.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\Hearth"; Filename: "{app}\hearth.exe"; WorkingDir: "{app}"; Tasks: desktopicon
[Run]
Filename: "{app}\hearth.exe"; WorkingDir: "{app}"; Description: "Open Hearth"; Flags: nowait postinstall skipifsilent
[Messages]
FinishedLabel=Hearth is installed.%n%nStandalone sign-in requires Java 17+ and a personal MSA Client ID configured in Settings. See the installed README for instructions. Minecraft: Java Edition ownership is required.
