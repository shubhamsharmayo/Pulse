#ifndef AppVersion
  #error Supply the workspace version with build-installer.ps1.
#endif

[Setup]
AppId={{CB09841B-A099-41C6-B05C-687D2D28DE9D}
AppName=Pulse Desktop Optimizer
AppVersion={#AppVersion}
AppVerName=Pulse Desktop Optimizer {#AppVersion}
VersionInfoVersion={#AppVersion}.0
VersionInfoProductName=Pulse Desktop Optimizer
VersionInfoDescription=Pulse Desktop Optimizer Setup
VersionInfoOriginalFileName=Pulse-Setup-x64.exe
DefaultDirName={localappdata}\Programs\Pulse Desktop Optimizer
DefaultGroupName=Pulse Desktop Optimizer
DisableProgramGroupPage=yes
DisableDirPage=yes
DisableWelcomePage=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..
OutputBaseFilename=Pulse-Setup-x64
SetupIconFile=..\crates\optimizer-gui\Pulse.ico
UninstallDisplayIcon={app}\Pulse.exe
UninstallDisplayName=Pulse Desktop Optimizer
WizardStyle=modern dark
WizardImageFile=welcome.png
WizardSmallImageFile=logo.png
Compression=lzma2
SolidCompression=yes
RestartApplications=no
AllowCancelDuringInstall=no

[Tasks]
Name: desktopicon; Description: "Create a &desktop shortcut"; Flags: unchecked

[Files]
Source: "..\target\MicrosoftEdgeWebview2Setup.exe"; Flags: dontcopy
Source: "..\Pulse.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Pulse"; Filename: "{app}\Pulse.exe"; WorkingDir: "{app}"; Comment: "Pulse Desktop Optimizer"
Name: "{userdesktop}\Pulse"; Filename: "{app}\Pulse.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\Pulse.exe"; Description: "Launch Pulse"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent

[Messages]
WelcomeLabel1=Install Pulse Desktop Optimizer
WelcomeLabel2=Monitor CPU and memory usage and review background processes before making changes.%n%nSetup will install Pulse for your Windows account and add it to your Start menu.
FinishedLabel=Pulse is ready. Open it from the Start menu to check your system.

[Code]
function WebViewInstalled(Root: Integer): Boolean;
var
  Version: String;
begin
  Result := RegQueryStringValue(Root,
    'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', Version)
    and (Version <> '') and (Version <> '0.0.0.0');
end;

function HasWebView: Boolean;
begin
  Result := WebViewInstalled(HKLM32) or WebViewInstalled(HKCU32);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Result := '';
  if HasWebView then Exit;

  Result := 'Pulse requires Microsoft Edge WebView2 Runtime. Install the runtime and try again.';
  if WizardSilent then Exit;
  if MsgBox('Pulse needs Microsoft Edge WebView2 Runtime. Download and install it from Microsoft now? This requires an internet connection.',
            mbConfirmation, MB_YESNO) <> IDYES then Exit;

  ExtractTemporaryFile('MicrosoftEdgeWebview2Setup.exe');
  WizardForm.StatusLabel.Caption := 'Installing Microsoft Edge WebView2 Runtime...';
  if Exec(ExpandConstant('{tmp}\MicrosoftEdgeWebview2Setup.exe'), '/silent /install',
          '', SW_HIDE, ewWaitUntilTerminated, Code) then
    if HasWebView then Result := '';
end;
