; Inno Setup script for scryglass. Compiled by `cargo xtask package`, which
; passes AppVersion, BinPath, and SrcRoot via /D defines.
;
; Per-user install (no admin): PrivilegesRequired=lowest + {autopf} resolves to
; %LocalAppData%\Programs\scryglass. The point of the installer is a STABLE path
; so the in-app "Open with" registration (Settings) keeps working across updates.
; File associations are written by the app, not here. The uninstaller removes them.

#define AppName "scryglass"

[Setup]
AppId={{8B6C3F2A-1D4E-4A9B-9C7E-2F5A8D1B3C6E}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=Cameron Kinsella
DefaultDirName={autopf}\scryglass
DefaultGroupName=scryglass
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
SetupIconFile={#SrcRoot}\assets\icon.ico
UninstallDisplayIcon={app}\scryglass.exe
LicenseFile={#SrcRoot}\LICENSE
Compression=lzma
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Tells Explorer to drop the removed associations from its menus.
ChangesAssociations=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "{#BinPath}"; DestDir: "{app}"; DestName: "scryglass.exe"; Flags: ignoreversion
Source: "{#SrcRoot}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SrcRoot}\THIRD-PARTY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SrcRoot}\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\scryglass"; Filename: "{app}\scryglass.exe"
Name: "{group}\Uninstall scryglass"; Filename: "{uninstallexe}"

[Run]
Filename: "{app}\scryglass.exe"; Description: "Launch scryglass"; Flags: nowait postinstall skipifsilent

[Code]
// Whether the registered copy is the one being uninstalled. A portable copy may
// have registered itself since, and its entries are not ours to remove.
function RegisteredByThisInstall: Boolean;
var
  Command: String;
begin
  Result := RegQueryStringValue(HKEY_CURRENT_USER,
      'Software\Classes\scryglass.image\shell\open\command', '', Command) and
    (Pos(Lowercase(ExpandConstant('{app}\scryglass.exe')), Lowercase(Command)) > 0);
end;

// Undo the registration made from the app's settings. Mirrors
// `unregister_file_associations` in src/platform/shell.rs. The "Open with" lists
// belong to every app, so only our own values are deleted from them. Walking the
// extensions also catches formats a past version supported.
procedure RemoveFileAssociations;
var
  ProgIds: array[0..2] of String;
  Extensions: TArrayOfString;
  I, J: Integer;
begin
  ProgIds[0] := 'scryglass.image';
  ProgIds[1] := 'scryglass.video';
  ProgIds[2] := 'scryglass.comic';

  if RegGetSubkeyNames(HKEY_CURRENT_USER, 'Software\Classes', Extensions) then
    for I := 0 to GetArrayLength(Extensions) - 1 do
      if Copy(Extensions[I], 1, 1) = '.' then
        for J := 0 to 2 do
          RegDeleteValue(HKEY_CURRENT_USER,
            'Software\Classes\' + Extensions[I] + '\OpenWithProgids', ProgIds[J]);

  for J := 0 to 2 do
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\' + ProgIds[J]);
  RegDeleteValue(HKEY_CURRENT_USER, 'Software\RegisteredApplications', 'scryglass');
  RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\scryglass');
end;

// The app writes settings to %AppData%\scryglass and a thumbnail cache to
// %LocalAppData%\scryglass. Offer to remove them, since Inno only tracks the
// installed program files.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if (CurUninstallStep = usUninstall) and RegisteredByThisInstall then
    RemoveFileAssociations;
  if CurUninstallStep = usPostUninstall then
  begin
    if MsgBox('Also remove your scryglass settings and cached thumbnails?' + #13#10 +
        'Choose No to keep them for a future reinstall.',
        mbConfirmation, MB_YESNO) = IDYES then
    begin
      DelTree(ExpandConstant('{userappdata}\scryglass'), True, True, True);
      DelTree(ExpandConstant('{localappdata}\scryglass'), True, True, True);
    end;
  end;
end;
