; Defines are supplied by build-installers.yml.
; The old installer did not declare AppId so Inno used AppName=Winmozhi.
[Setup]
AppId=Winmozhi
AppName=Winmozhi
AppVersion={#AppVersionValue}
AppPublisher=Anandhu Vasudev
AppPublisherURL=https://winmozhi.com/
AppSupportURL=https://winmozhi.com/
DefaultDirName={autopf}\Winmozhi
DefaultGroupName=Winmozhi
OutputDir={#OutputPath}
OutputBaseFilename=WinMozhi_Installer_{#ArchLabel}
Compression=lzma2
SolidCompression=yes
PrivilegesRequired=lowest
SetupIconFile={#IconPath}
UninstallDisplayIcon={app}\rust\winmozhi-app.exe
ArchitecturesAllowed={#Architecture}
ArchitecturesInstallIn64BitMode={#Architecture}
AppMutex=Local\Winmozhi_Main_Instance
CloseApplications=yes
RestartApplications=no
WizardStyle=modern

; Separate Rust runtime from any older .NET/WinUI DLLs in the root.
; The legacy installation root and uninstall ID are preserved.
[Files]
Source: "{#PayloadPath}\*"; DestDir: "{app}\rust"; Flags: ignoreversion recursesubdirs createallsubdirs

[InstallDelete]
; Only retire the exact old entry point. Never delete user preferences/history.
Type: files; Name: "{app}\Winmozhi.UI.exe"

[Icons]
Name: "{autoprograms}\Winmozhi"; Filename: "{app}\rust\winmozhi-app.exe"; WorkingDir: "{app}\rust"
Name: "{autodesktop}\Winmozhi"; Filename: "{app}\rust\winmozhi-app.exe"; WorkingDir: "{app}\rust"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop icon"; GroupDescription: "Additional icons:"

[Run]
Filename: "{app}\rust\winmozhi-app.exe"; Description: "Launch Winmozhi"; Flags: nowait postinstall skipifsilent shellexec; WorkingDir: "{app}\rust"

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  StartupName = 'WinmozhiStartup';

function CurrentStartupCommand(): String;
begin
  Result := '"' + ExpandConstant('{app}\rust\winmozhi-app.exe') + '" --background';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Existing, OldCommand: String;
begin
  if CurStep = ssPostInstall then
  begin
    OldCommand := '"' + ExpandConstant('{app}\Winmozhi.UI.exe') + '"';
    if RegQueryStringValue(HKCU, RunKey, StartupName, Existing) then
    begin
      { Only migrate the previous installer's exact command; respect other choices. }
      if CompareText(Existing, OldCommand) = 0 then
      begin
        if not RegWriteStringValue(HKCU, RunKey, StartupName, CurrentStartupCommand()) then
          Log('Unable to migrate Winmozhi startup command.');
      end;
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Existing: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    if RegQueryStringValue(HKCU, RunKey, StartupName, Existing) then
    begin
      if CompareText(Existing, CurrentStartupCommand()) = 0 then
        RegDeleteValue(HKCU, RunKey, StartupName);
    end;
  end;
end;
