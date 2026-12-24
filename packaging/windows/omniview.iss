; OmniView Windows Installer (Inno Setup 6)
; Per-user install by default (no admin/UAC required).
; All file associations are opt-in and unchecked by default.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{D94B9E3A-6A52-4F43-9F7A-2E7B7F1E4C91}
AppName=OmniView
AppVersion={#AppVersion}
AppPublisher=OmniView Contributors
AppPublisherURL=https://github.com/psdtech07-pixel/OmniView
AppSupportURL=https://github.com/psdtech07-pixel/OmniView/issues
DefaultDirName={localappdata}\Programs\OmniView
DefaultGroupName=OmniView
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\..\dist\windows
OutputBaseFilename=OmniView-v{#AppVersion}-windows-x64-setup
SetupIconFile=..\..\assets\branding\omniview.ico
UninstallDisplayIcon={app}\omniview.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "assoc_pdf";  Description: "Register OmniView for .pdf files (Open with)";  GroupDescription: "Optional file associations:"; Flags: unchecked
Name: "assoc_doc";  Description: "Register OmniView for .docx, .odt, .rtf files";  GroupDescription: "Optional file associations:"; Flags: unchecked
Name: "assoc_ppt";  Description: "Register OmniView for .pptx, .odp files";        GroupDescription: "Optional file associations:"; Flags: unchecked
Name: "assoc_xls";  Description: "Register OmniView for .xlsx, .ods, .csv, .tsv files"; GroupDescription: "Optional file associations:"; Flags: unchecked
Name: "assoc_book"; Description: "Register OmniView for .epub, .fb2, .md files";   GroupDescription: "Optional file associations:"; Flags: unchecked

[Files]
Source: "..\..\dist\win-stage\omniview.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\win-stage\pdfium.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\win-stage\wordcraft-bridge.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\win-stage\deckcraft-bridge.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\branding\omniview.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE-MIT"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\..\LICENSE-APACHE"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\..\dist\win-stage\licenses\PDFIUM-LICENSE"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\OmniView"; Filename: "{app}\omniview.exe"; IconFilename: "{app}\omniview.ico"
Name: "{group}\Uninstall OmniView"; Filename: "{uninstallexe}"
Name: "{autodesktop}\OmniView"; Filename: "{app}\omniview.exe"; IconFilename: "{app}\omniview.ico"; Tasks: desktopicon

[Registry]
; Register application ProgIDs under HKCU (never overwrites existing defaults silently).
Root: HKCU; Subkey: "Software\Classes\OmniView.Document"; ValueType: string; ValueName: ""; ValueData: "OmniView Document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\OmniView.Document\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\omniview.exe,0"
Root: HKCU; Subkey: "Software\Classes\OmniView.Document\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\omniview.exe"" ""%1"""

; Opt-in "Open with" registrations
Root: HKCU; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_pdf
Root: HKCU; Subkey: "Software\Classes\.docx\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_doc
Root: HKCU; Subkey: "Software\Classes\.odt\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_doc
Root: HKCU; Subkey: "Software\Classes\.rtf\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_doc
Root: HKCU; Subkey: "Software\Classes\.pptx\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_ppt
Root: HKCU; Subkey: "Software\Classes\.odp\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_ppt
Root: HKCU; Subkey: "Software\Classes\.xlsx\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_xls
Root: HKCU; Subkey: "Software\Classes\.ods\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_xls
Root: HKCU; Subkey: "Software\Classes\.csv\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_xls
Root: HKCU; Subkey: "Software\Classes\.tsv\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_xls
Root: HKCU; Subkey: "Software\Classes\.epub\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_book
Root: HKCU; Subkey: "Software\Classes\.fb2\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_book
Root: HKCU; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: string; ValueName: "OmniView.Document"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assoc_book

[Run]
Filename: "{app}\omniview.exe"; Description: "{cm:LaunchProgram,OmniView}"; Flags: nowait postinstall skipifsilent
