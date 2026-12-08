; The Windows installer. Build with: ISCC /DVersion=x.y.z packaging\windows\thrum.iss
; after the build workflow has filled dist\Thrum (thrum.exe, licenses\).

[Setup]
AppId={{B4D8A312-9E04-4F2C-A81B-3D71F0E942A1}
AppName=Thrum
AppVersion={#Version}
AppPublisher=webhookstudios
AppPublisherURL=https://webhookstudioapps.netlify.app
DefaultDirName={autopf}\Thrum
DefaultGroupName=Thrum
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=Thrum-{#Version}-windows-setup
SetupIconFile=..\icons\thrum.ico
UninstallDisplayIcon={app}\thrum.exe
LicenseFile=..\..\LICENSE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes

[Tasks]
Name: desktopicon; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "..\..\dist\Thrum\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[Icons]
Name: "{autoprograms}\Thrum"; Filename: "{app}\thrum.exe"
Name: "{autodesktop}\Thrum"; Filename: "{app}\thrum.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\.thrum"; ValueType: string; ValueData: "Thrum.Project"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Thrum.Project"; ValueType: string; ValueData: "Thrum Project"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Thrum.Project\DefaultIcon"; ValueType: string; ValueData: """{app}\thrum.exe"",0"
Root: HKA; Subkey: "Software\Classes\Thrum.Project\shell\open\command"; ValueType: string; ValueData: """{app}\thrum.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\Applications\thrum.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Thrum"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\thrum.exe\shell\open\command"; ValueType: string; ValueData: """{app}\thrum.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\Applications\thrum.exe\SupportedTypes"; ValueType: string; ValueName: ".thrum"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\thrum.exe\SupportedTypes"; ValueType: string; ValueName: ".wav"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\thrum.exe\SupportedTypes"; ValueType: string; ValueName: ".mp3"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\thrum.exe\SupportedTypes"; ValueType: string; ValueName: ".flac"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\thrum.exe\SupportedTypes"; ValueType: string; ValueName: ".ogg"; ValueData: ""
