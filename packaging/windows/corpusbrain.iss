; Per-user Inno Setup installer for corpusbrain (Windows 10 2004+ / Windows 11).
; Installs under %LOCALAPPDATA%\Programs\corpusbrain with no UAC elevation required.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef StageDir
  #define StageDir "dist\stage"
#endif
#ifndef OutputDir
  #define OutputDir "dist"
#endif

[Setup]
AppId={{8D6B4F43-2E68-4A0C-9F3D-4A01C8C93A12}
AppName=corpusbrain
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\corpusbrain
DefaultGroupName=corpusbrain
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
Compression=lzma2
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=corpusbrain-{#AppVersion}-windows-x64-setup
UninstallDisplayName=corpusbrain

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{userprograms}\corpusbrain\corpusbrain"; Filename: "{app}\corpusbrain-desktop.exe"; Parameters: """{app}\corpusbrain.exe"""; WorkingDir: "{app}"
Name: "{userprograms}\corpusbrain\Uninstall corpusbrain"; Filename: "{uninstallexe}"

[Run]
Filename: "{app}\corpusbrain-desktop.exe"; Parameters: """{app}\corpusbrain.exe"""; Description: "Launch corpusbrain"; Flags: nowait postinstall skipifsilent
