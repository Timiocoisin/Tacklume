[Setup]
AppId={{4FA1D5D1-F944-42C8-96F4-FBFE8CF2B91E}
AppName=Tacklume
AppVersion=1.0.0
DefaultDirName={localappdata}\Programs\Tacklume
DefaultGroupName=Tacklume
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
OutputBaseFilename=Tacklume-1.0.0-Setup-x64
SetupIconFile=..\apps\desktop\assets\Tacklume.ico
UninstallDisplayIcon={app}\Tacklume.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "..\dist\Tacklume.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Tacklume"; Filename: "{app}\Tacklume.exe"; WorkingDir: "{app}"
