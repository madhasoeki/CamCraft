; Inno Setup 6 script for CamCraft Windows Installer
#ifndef MyAppVersion
  #define MyAppVersion "0.3.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\desktop\target\release"
#endif

[Setup]
AppId={{7A9B4C2E-6F1D-4E8A-9B3C-2D5F8A1E4C6B}}
AppName=CamCraft
AppVersion={#MyAppVersion}
AppVerName=CamCraft v{#MyAppVersion}
AppPublisher=ArtCraft
AppPublisherURL=https://github.com/madhasoeki/CamCraft
AppSupportURL=https://github.com/madhasoeki/CamCraft/issues
AppUpdatesURL=https://github.com/madhasoeki/CamCraft/releases
DefaultDirName={autopf}\CamCraft
DefaultGroupName=CamCraft
AllowNoIcons=yes
LicenseFile=..\..\LICENSE-MIT
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
SetupIconFile=camcraft.ico
UninstallDisplayIcon={app}\camcraft.ico
OutputBaseFilename=CamCraft-Setup-v{#MyAppVersion}-x86_64
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#SourceDir}\camcraft-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\camcraft-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\camcraft_vcam_dshow.dll"; DestDir: "{app}"; Flags: ignoreversion regserver 64bit restartreplace uninsrestartdelete
Source: "camcraft.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\desktop\crates\camcraft-gui\assets\fonts\OFL-Inter.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\CamCraft"; Filename: "{app}\camcraft-gui.exe"; IconFilename: "{app}\camcraft.ico"
Name: "{autodesktop}\CamCraft"; Filename: "{app}\camcraft-gui.exe"; IconFilename: "{app}\camcraft.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\camcraft-gui.exe"; Description: "{cm:LaunchProgram,CamCraft}"; Flags: nowait postinstall skipifsilent
