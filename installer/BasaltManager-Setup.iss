; Basalt Manager — установщик Windows (партия W6, Inno Setup 6).
;
; Решения (аудит 14.3):
;   * exe — BasaltManager.exe, установщик — BasaltManager-Setup.exe;
;   * каталог установки %LOCALAPPDATA%\Basalt Manager (паритет _win_app_dir),
;     персонально, без повышения прав (PrivilegesRequired=lowest);
;   * автозапуск (HKCU Run «Basalt Manager» = exe --no-browser) пишет
;     установщик (задача «Автозапуск»), приложение его только снимает;
;   * запись Uninstall — штатная ветка Inno {AppId}_is1; BasaltManager.exe
;     --uninstall снимает и её (install.rs, WIN_INNO_UNINSTALL_KEY) — оба
;     пути удаления оставляют систему чистой.
;
; Арт: art/wizard.bmp (картинка мастера), art/icon.ico (иконка установщика
; и ресурс exe), art/info.txt (страница «Что устанавливается») — генератор
; tools/gen-installer-art.rs, арты коммитятся.
;
; Сборка: tools/build-installer-windows.sh (exe с иконкой → iscc под Wine,
; префикс /tmp/opencode/wine-smoke, Inno Setup 6.7.4).

#define MyAppName "Basalt Manager"
#define MyAppVersion "1.0"
#define MyAppExeName "BasaltManager.exe"
; Фиксированный GUID: --uninstall приложения снимает и эту запись Uninstall.
; Менять только вместе с install.rs (WIN_INNO_UNINSTALL_KEY). Формат: «{{» —
; экранированная открывающая скобка Inno, закрывающая — скобка самого GUID;
; ключ реестра получается «{GUID}_is1».
#define MyAppId "{{E4A33C4C-4696-4901-AFE9-F00594EF4A55}"

[Setup]
AppId={#MyAppId}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher=Basalt
DefaultDirName={localappdata}\Basalt Manager
DisableProgramGroupPage=yes
DefaultGroupName={#MyAppName}
PrivilegesRequired=lowest
OutputDir=../dist
OutputBaseFilename=BasaltManager-Setup
SetupIconFile=art\icon.ico
WizardStyle=classic
WizardImageFile=art\wizard.bmp
WizardSmallImageFile=art\wizard-small.bmp
InfoBeforeFile=art\info.txt
Compression=lzma2/max
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayName={#MyAppName}
; Иконка в «Параметры → Установленные приложения» / «Программы и компоненты»:
; Inno пишет её в DisplayIcon ветки Uninstall. Указываем сам exe (не .ico) —
; Windows извлекает логотип из его MainIcon-ресурса (icon.rc id 1). Без этой
; директивы система показывает дефолтную значок (см. StackOverflow 5170456).
UninstallDisplayIcon={app}\{#MyAppExeName}

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
; Максимально короткое описание: даже «Автозапуск при входе / Autostart»
; обрезалось на странице задач (классический мастер у́зок — справа картинка
; wizard.bmp). Пояснение «значок в трее, без браузера» — на стр. информации.
; Текст через {cm:...} — переводится на язык установщика ([CustomMessages]).
Name: "autostart"; Description: "{cm:AutostartTask}"

[CustomMessages]
en.AutostartTask=Autostart
ru.AutostartTask=Автозапуск
en.UninstallStateQ=Also delete the program's settings and logs?#13#10#13#10Yes — delete everything (clean slate).#13#10No — keep settings and logs (reinstalling will restore them).
ru.UninstallStateQ=Удалить также настройки и логи программы?#13#10#13#10Да — удалить всё (чистый след).#13#10Нет — сохранить настройки и логи (переустановка их вернёт).
en.UninstallModelsQ=Delete the models folder (installed .basalt files)?#13#10#13#10Yes — delete the models along with the rest of the traces.#13#10No — keep the models.
ru.UninstallModelsQ=Удалить папку с моделями (установленные .basalt)?#13#10#13#10Да — удалить модели вместе с остальными следами.#13#10Нет — сохранить модели.

[Files]
Source: "dist\{#MyAppExeName}"; DestDir: "{app}"; DestName: "{#MyAppExeName}"; Flags: ignoreversion
; WebView2Loader.dll рядом с exe: на gnu-цели ссылка на него динамическая
; (требование Microsoft: learn.microsoft.com/edge/webview2/concepts/distribution)
Source: "dist\WebView2Loader.dll"; DestDir: "{app}"; DestName: "WebView2Loader.dll"; Flags: ignoreversion

[Registry]
; Автозапуск: uninsdeletevalue снимает значение при УДАЛЕНИИ (deletevalue —
; это флаг установки «снять старое значение перед записью», при удалении он
; ничего не даёт — значение оставалось в Run и висло после удаления);
; приложение (BasaltManager.exe --uninstall) снимает его же — паритет
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#MyAppName}"; ValueData: """{app}\{#MyAppExeName}"" --no-browser"; Tasks: autostart; Flags: uninsdeletevalue

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"

[Code]
// Гасим Basalt Manager и его сервер ПЕРЕД удалением файлов: у запущенного
// процесса exe занят, и Inno при удалении не успевает его удалить — папка
// установки оставалась, потому что программа работала в фоне (трей/автозапуск).
// Inno сам приложения при удалении не закрывает (CloseApplications работает
// только при установке), поэтому taskkill здесь. Вызывается из usUninstall —
// этот момент наступает уже ПОСЛЕ подтверждения пользователя и до удаления.
procedure KillBasaltProcesses;
var
  PidText: AnsiString; // LoadStringFromFile принимает именно AnsiString
  Pid: string;
  Code: Integer;
begin
  // менеджер: по имени образа (pid из manager.json может устареть)
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM BasaltManager.exe', '',
    SW_HIDE, ewWaitUntilTerminated, Code);
  // сервер Basalt: дерево процессов по pid из server.pid (как делает
  // BasaltManager.exe --uninstall)
  if LoadStringFromFile(ExpandConstant('{localappdata}\basalt-manager\server.pid'), PidText) then
  begin
    Pid := Trim(String(PidText));
    // Pascal Script не поддерживает множества — проверка числа через StrToIntDef
    if StrToIntDef(Pid, 0) > 0 then
      Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /T /PID ' + Pid, '',
        SW_HIDE, ewWaitUntilTerminated, Code);
  end;
  // пауза ~2 с: процессу нужно время освободить образ exe, иначе первое
  // же удаление файла попадёт в занятый дескриптор
  Exec(ExpandConstant('{cmd}'), '/c ping 127.0.0.1 -n 3 >nul', '',
    SW_HIDE, ewWaitUntilTerminated, Code);
end;

// Удаление: как у Python/BasaltManager.exe --uninstall — спросить про следы
// (настройки/логи) и модели; движок не трогаем никогда. Штатный uninstall
// Inno эти каталоги не удаляет (это не его файлы), поэтому уборка здесь.
// Синтаксис проверен iscc 6.7: MB_YESNO/IDYES (Windows-стиль), DelTree,
// DirExists, CurUninstallStepChanged/usPostUninstall. В тихом режиме
// (/<silent>) MsgBox не показывается — уборка пропускается (безопасно).
// Тексты вопросов — через {cm:...} ([CustomMessages]): en и ru.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  StateDir, ModelsDir: string;
begin
  if CurUninstallStep = usUninstall then
    KillBasaltProcesses;
  if CurUninstallStep <> usPostUninstall then
    Exit;
  StateDir := ExpandConstant('{localappdata}\basalt-manager');
  if MsgBox(ExpandConstant('{cm:UninstallStateQ}'),
    mbConfirmation, MB_YESNO) = IDYES then
    DelTree(StateDir, True, True, True);
  ModelsDir := ExpandConstant('{localappdata}\Basalt\models');
  if DirExists(ModelsDir) then
    if MsgBox(ExpandConstant('{cm:UninstallModelsQ}'),
      mbConfirmation, MB_YESNO) = IDYES then
      DelTree(ModelsDir, True, True, True);
end;