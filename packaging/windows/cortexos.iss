; Per-user Inno Setup installer for cortexOS (Windows 10 2004+ / Windows 11).
; Installs under %LOCALAPPDATA%\Programs\cortexos with no UAC elevation required.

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
AppName=cortexOS
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\cortexos
DefaultGroupName=cortexOS
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
Compression=lzma2
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=cortexos-{#AppVersion}-windows-x64-setup
UninstallDisplayName=cortexOS

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{userprograms}\cortexOS\cortexOS"; Filename: "{app}\cortexos-desktop.exe"; Parameters: """{app}\cortexos.exe"""; WorkingDir: "{app}"
Name: "{userprograms}\cortexOS\Uninstall cortexOS"; Filename: "{uninstallexe}"

[Run]
Filename: "{app}\cortexos-desktop.exe"; Parameters: """{app}\cortexos.exe"""; Description: "Launch cortexOS"; Flags: nowait postinstall skipifsilent
; Registers cortexOS with the coding agents installed for this user (Claude Code, Claude Desktop,
; Codex, Cursor, VS Code, Windsurf, Gemini) and adds its skill. Per-user files only; untick to skip.
Filename: "{app}\cortexos.exe"; Parameters: "agent install"; Description: "Connect coding agents (Claude Code, Codex, Cursor, VS Code, Gemini)"; Flags: runhidden postinstall

; Records in the background from every sign-in (focus, idle, clipboard, Google documents if
; connected, linked devices) at idle priority, as this user. Untick to keep recording manual.
Filename: "{app}\cortexos.exe"; Parameters: "background install"; Description: "Record in the background (starts when you sign in)"; Flags: runhidden postinstall

[UninstallRun]
Filename: "{app}\cortexos.exe"; Parameters: "background uninstall"; Flags: runhidden; RunOnceId: "BackgroundUninstall"
Filename: "{app}\cortexos.exe"; Parameters: "agent uninstall"; Flags: runhidden; RunOnceId: "AgentUninstall"
