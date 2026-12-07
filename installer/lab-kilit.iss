; Lab Kilit - Windows kurulum programı (Inno Setup 6.3+)
;
; Derleme (depo kökünden, önce: cargo build --release --workspace):
;   iscc /DAppVersion=1.0.0 installer\lab-kilit.iss
; Çıktı: dist\LabKilit-Setup-<sürüm>-x64.exe
;
; 32 bit (önce: cargo build --release --workspace --target i686-pc-windows-msvc):
;   iscc /DAppVersion=1.0.0 /DArch=x86 /DBinDir=..\target\i686-pc-windows-msvc\release installer\lab-kilit.iss
; Çıktı: dist\LabKilit-Setup-<sürüm>-x86.exe
;
; Sessiz kurulum örnekleri:
;   LabKilit-Setup.exe /VERYSILENT /SUPPRESSMSGBOXES /COMPONENTS=istemci /SUNUCU=192.168.1.10 /GRUP=10-A
;   LabKilit-Setup.exe /VERYSILENT /SUPPRESSMSGBOXES /COMPONENTS=yonetim
; /SUNUCU verilmezse istemci yönetim bilgisayarını ağda otomatik bulur.
;
; Otomatik giriş (öğrenci bilgisayarı Windows şifresi sormadan açılır; ilk kurulumda varsayılan açık):
;   /OTOMATIKGIRIS=1 /OTOMATIKGIRISKULLANICI=ogrenci /OTOMATIKGIRISSIFRE=...   ayarla
;   /OTOMATIKGIRIS=0                                                         dokunma
; Sessiz güncellemelerde (önceki kurulum varsa) parametre verilmezse ayar değişmez.
;
; Anahtarlar (panelin Kurulum penceresinin oluşturduğu paketteki dosya; ağ yokken de açılabilsin):
;   /ANAHTARLAR=\\sunucu\paylasim\anahtarlar.json

#ifndef AppVersion
  #define AppVersion "1.0.0"
#endif
#define AppName "Lab Kilit"
#ifndef Arch
  #define Arch "x64"
#endif
#ifndef BinDir
  #define BinDir "..\target\release"
#endif

[Setup]
AppId={{6F1C7E2A-4B8D-4E6A-9C3B-1A2D5E7F9B10}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Lab Kilit
DefaultDirName={autopf}\LabKilit
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=admin
#if Arch == "x64"
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
OutputDir=..\dist
OutputBaseFilename=LabKilit-Setup-{#AppVersion}-{#Arch}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
LicenseFile=..\LICENSE
SetupIconFile=..\assets\ikon\lab-kilit.ico
UninstallDisplayIcon={app}\lab-yonetim.exe
UninstallDisplayName={#AppName}
CloseApplications=yes

[Languages]
Name: "turkish"; MessagesFile: "compiler:Languages\Turkish.isl"

[Types]
Name: "ogretmen"; Description: "Öğretmen / yönetim bilgisayarı"
Name: "ogrenci"; Description: "Öğrenci bilgisayarı"
Name: "tam"; Description: "Tam kurulum (yönetim + istemci)"
Name: "ozel"; Description: "Özel kurulum"; Flags: iscustom

[Components]
Name: "yonetim"; Description: "Yönetim paneli (lab-yonetim)"; Types: ogretmen tam
Name: "istemci"; Description: "Öğrenci istemcisi (lab-istemci, kilit ekranı)"; Types: ogrenci tam

[Tasks]
Name: "guvenlikduvari"; Description: "Güvenlik duvarında gerekli portlara izin ver"; GroupDescription: "Ağ:"
Name: "otobaslat"; Description: "İstemciyi tüm kullanıcılar için oturum açılışında başlat"; GroupDescription: "İstemci:"; Components: istemci
Name: "gonderkisayol"; Description: "Masaüstüne ""Dosya Gönder"" kısayolu koy"; GroupDescription: "İstemci:"; Components: istemci
Name: "masaustu"; Description: "Masaüstüne yönetim paneli kısayolu koy"; GroupDescription: "Yönetim:"; Components: yonetim

[Files]
Source: "{#BinDir}\lab-yonetim.exe"; DestDir: "{app}"; Components: yonetim; Flags: ignoreversion
Source: "{#BinDir}\lab-istemci.exe"; DestDir: "{app}"; Components: istemci; Flags: ignoreversion
; Lab Kilit servisi (uzaktan güncelleme, çevrimdışı mobil kod): SYSTEM olarak ayrı adlı kopyadan çalışır,
; böylece güncelleme sırasında lab-istemci.exe kilitli kalmaz.
Source: "{#BinDir}\lab-istemci.exe"; DestDir: "{app}"; DestName: "lab-kilit-servis.exe"; Components: istemci; Flags: ignoreversion
; Yönetim panelindeki "Kurulum" penceresinin öğrenci paketi oluşturabilmesi için istemcinin bir kopyası
Source: "{#BinDir}\lab-istemci.exe"; DestDir: "{app}\dagitim"; Components: yonetim and not istemci; Flags: ignoreversion
; Kilit ekranında video oynatmak için ffmpeg (derleme klasöründe varsa eklenir; CI x64 için indirir).
#define FfmpegExe AddBackslash(SourcePath) + BinDir + "\ffmpeg.exe"
#if FileExists(FfmpegExe)
Source: "{#BinDir}\ffmpeg.exe"; DestDir: "{app}"; Components: istemci; Flags: ignoreversion
Source: "{#BinDir}\ffmpeg.exe"; DestDir: "{app}\dagitim"; Components: yonetim and not istemci; Flags: ignoreversion
Source: "{#BinDir}\ffmpeg-LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
#endif
Source: "..\README.md"; DestDir: "{app}"; DestName: "BENIOKU.md"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Lab Kilit Yönetim"; Filename: "{app}\lab-yonetim.exe"; Components: yonetim
Name: "{group}\Lab Kilit Yönetim (konsol)"; Filename: "{app}\lab-yonetim.exe"; Parameters: "--konsol"; Components: yonetim
Name: "{autodesktop}\Lab Kilit Yönetim"; Filename: "{app}\lab-yonetim.exe"; Components: yonetim; Tasks: masaustu
Name: "{group}\Lab Kilit Dosya Gönder"; Filename: "{app}\lab-istemci.exe"; Parameters: "gonder"; Components: istemci
Name: "{commondesktop}\Lab Kilit Dosya Gönder"; Filename: "{app}\lab-istemci.exe"; Parameters: "gonder"; Components: istemci; Tasks: gonderkisayol
Name: "{group}\Lab Kilit Kaldır"; Filename: "{uninstallexe}"

[Registry]
Root: HKLM; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "LabKilit"; ValueData: """{app}\lab-istemci.exe"""; Flags: uninsdeletevalue; Components: istemci; Tasks: otobaslat

[Run]
; Güvenlik duvarı: önce eski kurallar silinir, sonra eklenir (yeniden kurulumda çift kural oluşmaz).
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""LabKilit TCP"""; Flags: runhidden; Components: yonetim; Tasks: guvenlikduvari
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""LabKilit UDP"""; Flags: runhidden; Components: yonetim; Tasks: guvenlikduvari
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""LabKilit TCP"" dir=in action=allow protocol=TCP localport=7877,7878"; Flags: runhidden; Components: yonetim; Tasks: guvenlikduvari; StatusMsg: "Güvenlik duvarı ayarlanıyor..."
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""LabKilit UDP"" dir=in action=allow protocol=UDP localport=7879"; Flags: runhidden; Components: yonetim; Tasks: guvenlikduvari
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""LabKilit Dosya"""; Flags: runhidden; Components: istemci; Tasks: guvenlikduvari
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""LabKilit Dosya"" dir=in action=allow protocol=TCP localport=7880"; Flags: runhidden; Components: istemci; Tasks: guvenlikduvari
; Lab Kilit servisini zamanlanmış görev olarak kaydet ve başlat (açılışta, SYSTEM)
Filename: "{app}\lab-kilit-servis.exe"; Parameters: "servis-kur"; Flags: runhidden; Components: istemci; StatusMsg: "Lab Kilit servisi kuruluyor..."
; Kurulum bitince
Filename: "{app}\lab-yonetim.exe"; Description: "Lab Kilit Yönetim panelini başlat"; Flags: postinstall nowait skipifsilent runasoriginaluser; Components: yonetim
; Panelden yapılan güncellemede (/PANELIBASLAT=1) kurulum bitince panel yeniden açılır.
Filename: "{app}\lab-yonetim.exe"; Flags: nowait runasoriginaluser; Components: yonetim; Check: PanelBaslat
Filename: "{app}\lab-istemci.exe"; Description: "Lab Kilit istemcisini şimdi başlat"; Flags: postinstall nowait skipifsilent runasoriginaluser unchecked; Components: istemci

[UninstallRun]
; Yalnızca Lab Kilit'in açtığı otomatik girişi kapatır.
Filename: "{app}\lab-kilit-servis.exe"; Parameters: "otomatik-giris-kaldir"; Flags: runhidden skipifdoesntexist; RunOnceId: "OtomatikGiris"
Filename: "{app}\lab-kilit-servis.exe"; Parameters: "servis-kaldir"; Flags: runhidden skipifdoesntexist; RunOnceId: "Servis"
Filename: "{sys}\taskkill.exe"; Parameters: "/f /im lab-kilit-servis.exe"; Flags: runhidden; RunOnceId: "KillServis"
Filename: "{sys}\taskkill.exe"; Parameters: "/f /im lab-istemci.exe"; Flags: runhidden; RunOnceId: "KillIstemci"
Filename: "{sys}\taskkill.exe"; Parameters: "/f /im lab-yonetim.exe"; Flags: runhidden; RunOnceId: "KillYonetim"
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""LabKilit TCP"""; Flags: runhidden; RunOnceId: "FwTcp"
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""LabKilit UDP"""; Flags: runhidden; RunOnceId: "FwUdp"
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""LabKilit Dosya"""; Flags: runhidden; RunOnceId: "FwDosya"

[UninstallDelete]
Type: files; Name: "{app}\kurulum.json"
Type: dirifempty; Name: "{app}\dagitim"

[Code]
var
  ServerPage: TInputQueryWizardPage;
  AutoLoginPage: TInputQueryWizardPage;
  AutoLoginCheck: TNewCheckBox;
  AutoLoginWasInstalled: Boolean;

function SetEnvironmentVariable(lpName: String; lpValue: String): BOOL;
  external 'SetEnvironmentVariableW@kernel32.dll stdcall';

{ Önceki bir Lab Kilit kurulumu var mı? (güncellemede otomatik giriş ayarına dokunulmaz) }
function IsUpgrade: Boolean;
begin
  Result := RegKeyExists(HKLM, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6F1C7E2A-4B8D-4E6A-9C3B-1A2D5E7F9B10}_is1')
    or RegKeyExists(HKLM64, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6F1C7E2A-4B8D-4E6A-9C3B-1A2D5E7F9B10}_is1');
end;

procedure InitializeWizard;
begin
  AutoLoginWasInstalled := IsUpgrade;
  ServerPage := CreateInputQueryPage(wpSelectTasks,
    'İstemci ayarları',
    'Öğrenci bilgisayarı hangi yönetim bilgisayarına bağlansın?',
    'Sunucu adresini boş bırakırsanız istemci yönetim bilgisayarını yerel ağda otomatik bulur. ' +
    'Yönetim bilgisayarı farklı bir alt ağdaysa IP adresini yazın. Grup (sınıf) isteğe bağlıdır; ' +
    'öğretmen daha sonra panelden de atayabilir.');
  ServerPage.Add('Yönetim bilgisayarı adresi (ör. 192.168.1.10):', False);
  ServerPage.Add('Grup / sınıf (ör. 10-A):', False);
  ServerPage.Values[0] := ExpandConstant('{param:SUNUCU|}');
  ServerPage.Values[1] := ExpandConstant('{param:GRUP|}');

  AutoLoginPage := CreateInputQueryPage(ServerPage.ID,
    'Otomatik giriş',
    'Bilgisayar açılınca Windows şifre sormadan oturum açsın mı?',
    'Öğrenci bilgisayarı açılınca bu hesapla doğrudan masaüstüne gelinir; ekranı Lab Kilit korur. ' +
    'Hesabın şifresi varsa yazın (şifresizse boş bırakın). Şifre doğrulanır ve kayıt defterine düz metin ' +
    'yazılmaz, Windows''un korumalı LSA deposunda saklanır. Lab Kilit kaldırılınca otomatik giriş kapanır.');
  AutoLoginPage.Add('Kullanıcı hesabı:', False);
  AutoLoginPage.Add('Şifre:', True);
  AutoLoginPage.Values[0] := ExpandConstant('{param:OTOMATIKGIRISKULLANICI|{username}}');
  AutoLoginPage.Values[1] := ExpandConstant('{param:OTOMATIKGIRISSIFRE|}');
  AutoLoginCheck := TNewCheckBox.Create(AutoLoginPage);
  AutoLoginCheck.Parent := AutoLoginPage.Surface;
  AutoLoginCheck.Top := AutoLoginPage.Edits[1].Top + AutoLoginPage.Edits[1].Height + ScaleY(16);
  AutoLoginCheck.Width := AutoLoginPage.SurfaceWidth;
  AutoLoginCheck.Height := ScaleY(20);
  AutoLoginCheck.Caption := 'Otomatik girişi aç';
  { Yeni kurulumda varsayılan açık; güncellemede mevcut ayar korunur (işaretlenirse yeniden ayarlanır). }
  AutoLoginCheck.Checked := not AutoLoginWasInstalled;
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := ((PageID = ServerPage.ID) or (PageID = AutoLoginPage.ID)) and not WizardIsComponentSelected('istemci');
end;

{ Otomatik giriş ayarlansın mı? Sessiz kurulumda: /OTOMATIKGIRIS=1 açar, =0 dokunmaz; verilmezse
  yalnızca ilk kurulumda açılır (panelden yapılan uzaktan güncellemeler ayarı değiştirmez). }
function AutoLoginWanted: Boolean;
var
  P: String;
begin
  if WizardSilent then
  begin
    P := ExpandConstant('{param:OTOMATIKGIRIS|}');
    if P = '' then
      Result := not AutoLoginWasInstalled
    else
      Result := P = '1';
  end
  else
    Result := AutoLoginCheck.Checked;
end;

{ /ANAHTARLAR=<dosya>: panelin Kurulum penceresinde oluşturulan anahtarlar.json (panel anahtarı ve
  kilit açma anahtarları) Lab Kilit servisinin korumalı klasörüne aktarılır. }
procedure ImportKeys;
var
  F: String;
  Code: Integer;
begin
  F := ExpandConstant('{param:ANAHTARLAR|}');
  if F = '' then
    exit;
  if not FileExists(F) then
  begin
    Log('Anahtar dosyası bulunamadı: ' + F);
    if not WizardSilent then
      MsgBox('Anahtar dosyası bulunamadı: ' + F, mbError, MB_OK);
    exit;
  end;
  if not Exec(ExpandConstant('{app}\lab-kilit-servis.exe'), 'anahtar-yukle "' + F + '"', '',
              SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    Log(Format('Anahtarlar aktarılamadı (çıkış kodu %d).', [Code]));
end;

procedure SetupAutoLogin;
var
  User: String;
  Code: Integer;
begin
  User := Trim(AutoLoginPage.Values[0]);
  if (User = '') or (CompareText(User, 'SYSTEM') = 0) then
  begin
    Log('Otomatik giriş: kullanıcı yok, ayarlanmadı.');
    exit;
  end;
  { Şifre komut satırında görünmesin: ortam değişkeniyle alt sürece geçer. }
  SetEnvironmentVariable('LABKILIT_OTOMATIK_GIRIS_SIFRE', AutoLoginPage.Values[1]);
  try
    if not Exec(ExpandConstant('{app}\lab-kilit-servis.exe'), 'otomatik-giris-kur "' + User + '"', '',
                SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    begin
      Log(Format('Otomatik giriş ayarlanamadı (çıkış kodu %d).', [Code]));
      if not WizardSilent then
        MsgBox('Otomatik giriş ayarlanamadı: "' + User + '" hesabının şifresi yanlış ya da hesap bulunamadı.' + #13#10 +
               'Lab Kilit kuruldu; Windows açılışta şifre sormaya devam eder. Kurulumu yeniden çalıştırarak doğru şifreyle tekrar deneyebilirsiniz.',
               mbError, MB_OK);
    end;
  finally
    SetEnvironmentVariable('LABKILIT_OTOMATIK_GIRIS_SIFRE', '');
  end;
end;

function PanelBaslat: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:PANELIBASLAT|0}') = '1');
end;

function JsonEscape(const S: String): String;
begin
  Result := S;
  StringChangeEx(Result, '\', '\\', True);
  StringChangeEx(Result, '"', '\"', True);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  { Güncelleme sırasında çalışan programlar dosyaları kilitlemesin. }
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/f /im lab-istemci.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  { Servis, uzaktan güncellemede bu kurulumu başlatan süreçtir; kurulum ondan bağımsız sürer. }
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/f /im lab-kilit-servis.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/f /im lab-yonetim.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Lines: TArrayOfString;
begin
  if (CurStep = ssPostInstall) and WizardIsComponentSelected('istemci') and AutoLoginWanted then
    SetupAutoLogin;
  if (CurStep = ssPostInstall) and WizardIsComponentSelected('istemci') then
    ImportKeys;
  if (CurStep = ssPostInstall) and WizardIsComponentSelected('istemci') then
  begin
    { Sessiz güncelleme (ör. panelden "İndir ve Kur") sunucu/grup vermezse mevcut istemci
      ayarları korunur; aksi halde boş değerlerle üzerine yazılırdı. }
    if WizardSilent and (ExpandConstant('{param:SUNUCU|}') = '') and (ExpandConstant('{param:GRUP|}') = '')
       and FileExists(ExpandConstant('{app}\kurulum.json')) then
      exit;
    { Makine geneli istemci ayarları: yalnızca yöneticinin yazabildiği program klasöründe durur.
      Türkçe karakterler için UTF-8 yazılır. }
    SetArrayLength(Lines, 4);
    Lines[0] := '{';
    Lines[1] := '  "server": "' + JsonEscape(Trim(ServerPage.Values[0])) + '",';
    Lines[2] := '  "group": "' + JsonEscape(Trim(ServerPage.Values[1])) + '"';
    Lines[3] := '}';
    SaveStringsToUTF8File(ExpandConstant('{app}\kurulum.json'), Lines, False);
  end;
end;
