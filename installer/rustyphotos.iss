; Built by GitHub Actions: iscc /DVersion=0.1.0 installer\rustyphotos.iss
#ifndef Version
  #define Version "0.0.0"
#endif

[Setup]
AppId={{6E1C5D0B-6B0B-4C0B-9B54-3C2C4B7F9A21}
AppName=RustyPhotos
AppVersion={#Version}
VersionInfoVersion={#Version}
AppPublisher=RustyPhotos contributors
AppPublisherURL=https://github.com/chihabMe/rustyphotos
DefaultDirName={autopf}\RustyPhotos
DisableProgramGroupPage=yes
; Installs for the current user, so no administrator password is needed.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\rustyphotos.exe
LicenseFile=..\LICENSE
OutputDir=..\target
OutputBaseFilename=rustyphotos-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes

[Files]
Source: "..\target\release\rustyphotos.exe"; DestDir: "{app}"; Flags: ignoreversion

[Tasks]
Name: desktop; Description: "Desktop shortcut"; Flags: unchecked

[Icons]
Name: "{autoprograms}\RustyPhotos"; Filename: "{app}\rustyphotos.exe"
Name: "{autodesktop}\RustyPhotos"; Filename: "{app}\rustyphotos.exe"; Tasks: desktop

; Adds RustyPhotos to the "Open with" menu. It does not take over as the default program.
[Registry]
Root: HKA; Subkey: "Software\Classes\Applications\rustyphotos.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "RustyPhotos"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\rustyphotos.exe\shell\open\command"; ValueType: string; ValueData: """{app}\rustyphotos.exe"" ""%1"""
#define Ext(str E) "Root: HKA; Subkey: ""Software\Classes\Applications\rustyphotos.exe\SupportedTypes""; ValueType: string; ValueName: ""." + E + """; ValueData: """""
#emit Ext("jpg")
#emit Ext("jpeg")
#emit Ext("png")
#emit Ext("webp")
#emit Ext("heic")
#emit Ext("heif")
#emit Ext("gif")
#emit Ext("bmp")
#emit Ext("tif")
#emit Ext("tiff")
#emit Ext("svg")
#emit Ext("dng")
#emit Ext("cr2")
#emit Ext("cr3")
#emit Ext("nef")
#emit Ext("arw")
#emit Ext("orf")
#emit Ext("rw2")
#emit Ext("raf")
#emit Ext("pef")
#emit Ext("srw")
#emit Ext("mp4")
#emit Ext("mov")
#emit Ext("m4v")

[Run]
Filename: "{app}\rustyphotos.exe"; Description: "Start RustyPhotos"; Flags: nowait postinstall skipifsilent
