; Inno Setup script for sidePos (Windows 10 and later, 64-bit).
; Build:  ISCC.exe /DAppVersion=0.21.0 installer\sidepos.iss   (after cargo build --release -p sidepos-app)
; The result is dist\sidepos-setup-<version>.exe
;
; - Installs for the current user by default (no administrator rights needed); the wizard offers
;   "for all users" if the person has admin rights.
; - Running a newer installer upgrades in place (same AppId). Business data is NOT stored in the
;   install folder, so upgrades and uninstalls leave it alone.
; - The app itself makes a safety copy of the database before applying a database upgrade.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#define AppName "sidePos"
#define AppExe "sidepos.exe"

[Setup]
AppId={{6B1F7C52-3E0D-4C8A-9A55-2D7E41B3C9F0}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=sidePos
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
SetupIconFile=sidepos.ico
OutputDir=..\dist
OutputBaseFilename=sidepos-setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
MinVersion=10.0
; Close a running sidePos before replacing its files, and do not restart it automatically.
CloseApplications=yes
RestartApplications=no
UsePreviousAppDir=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "arabic"; MessagesFile: "Arabic.isl"

[CustomMessages]
english.DesktopIcon=Create a desktop shortcut
french.DesktopIcon=Créer un raccourci sur le Bureau
arabic.DesktopIcon=إنشاء اختصار على سطح المكتب
english.LaunchApp=Start sidePos
french.LaunchApp=Démarrer sidePos
arabic.LaunchApp=تشغيل sidePos
english.NoWebView2=Microsoft Edge WebView2 Runtime was not found. sidePos needs it to display its screens.%n%nIt is included with Windows 11 and with up-to-date Windows 10. On an older computer, install it once from Microsoft (needs internet for that single step), then start sidePos.%n%nContinue installing anyway?
french.NoWebView2=Microsoft Edge WebView2 Runtime est introuvable. sidePos en a besoin pour afficher ses écrans.%n%nIl est inclus dans Windows 11 et dans Windows 10 à jour. Sur un ancien ordinateur, installez-le une fois depuis Microsoft (internet nécessaire pour cette seule étape), puis démarrez sidePos.%n%nContinuer l'installation malgré tout ?
arabic.NoWebView2=لم يتم العثور على Microsoft Edge WebView2 Runtime، وهو مطلوب لعرض شاشات sidePos.%n%nيأتي مع Windows 11 ومع Windows 10 المحدَّث. على الأجهزة القديمة ثبّته مرة واحدة من Microsoft (يتطلب الإنترنت لهذه الخطوة فقط) ثم شغّل sidePos.%n%nهل تريد متابعة التثبيت على أي حال؟
english.DeleteData=Do you also want to delete the sidePos business data (products, sales, customers, users) stored on this computer?%n%nChoose No to keep it; it will be found again if you reinstall sidePos. Backups and exports in your Documents folder are never deleted.
french.DeleteData=Voulez-vous aussi supprimer les données de sidePos (produits, ventes, clients, utilisateurs) enregistrées sur cet ordinateur ?%n%nChoisissez Non pour les conserver ; elles seront retrouvées si vous réinstallez sidePos. Les sauvegardes et exports de votre dossier Documents ne sont jamais supprimés.
arabic.DeleteData=هل تريد أيضاً حذف بيانات sidePos (المنتجات والمبيعات والزبائن والمستخدمون) المخزنة على هذا الحاسوب؟%n%nاختر "لا" للاحتفاظ بها؛ ستجدها من جديد إذا أعدت تثبيت sidePos. النسخ الاحتياطية والتصديرات في مجلد المستندات لا تُحذف أبداً.

[Tasks]
Name: "desktopicon"; Description: "{cm:DesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "sidepos.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\sidepos.ico"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\sidepos.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchApp}"; Flags: nowait postinstall skipifsilent

[Code]
function WebView2Installed(): Boolean;
var
  v: String;
begin
  Result :=
    RegQueryStringValue(HKLM, 'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', v) or
    RegQueryStringValue(HKLM, 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', v) or
    RegQueryStringValue(HKCU, 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', v);
  if Result then
    Result := (v <> '') and (v <> '0.0.0.0');
end;

function InitializeSetup(): Boolean;
begin
  Result := True;
  if (not WizardSilent()) and (not WebView2Installed()) then
    Result := MsgBox(CustomMessage('NoWebView2'), mbConfirmation, MB_YESNO) = IDYES;
end;

// The business data lives in %APPDATA%\sidePos, outside the install folder, so a normal
// uninstall never touches it. Offer to remove it only when the person explicitly says so.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if (CurUninstallStep = usPostUninstall) and (not UninstallSilent()) then
    if MsgBox(CustomMessage('DeleteData'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DelTree(ExpandConstant('{userappdata}\sidePos'), True, True, True);
end;
