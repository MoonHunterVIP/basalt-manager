; Basalt Manager — установщик Windows (партия W6, Inno Setup 6).
;
; Решения (аудит 14.3):
;   * exe — BasaltManager.exe, установщик — BasaltManager-Setup.exe;
;   * единая корневая папка %LOCALAPPDATA%\Basalt: программа — в подпаке
;     manager (паритет _win_app_dir), движок — engine, модели — models,
;     состояние (настройки, логи) — state; персонально, без повышения прав
;     (PrivilegesRequired=lowest);
;   * автозапуск (HKCU Run «Basalt Manager» = exe --no-browser) пишет
;     установщик (задача «Автозапуск»), приложение его только снимает;
;   * запись Uninstall — штатная ветка Inno {AppId}_is1; BasaltManager.exe
;     --uninstall снимает и её (install.rs, WIN_INNO_UNINSTALL_KEY) — оба
;     пути удаления оставляют систему чистой;
;   * полное удаление: оба пути спрашивают про движок (--engine / вопрос
;     «Удалить движок Basalt?») и чистят его папку + кэш vision в %TEMP%;
;     актуальные пути движка/моделей берутся из settings.json (engine_dir /
;     models_dir), дефолт — {localappdata}\Basalt\engine и ...\Basalt\models;
;     BasaltManager.exe --full удаляет всё начисто (настройки, модели, движок)
;     без вопросов, логи удаляются всегда.
;
; Арт: art/wizard.bmp (картинка мастера), art/icon.ico (иконка установщика
; и ресурс exe), art/info.txt (страница «Что устанавливается») — генератор
; tools/gen-installer-art.rs, арты коммитятся.
;
; Сборка: tools/build-installer-windows.sh (exe с иконкой → iscc под Wine,
; префикс /tmp/opencode/wine-smoke, Inno Setup 6.7.4).

#define MyAppName "Basalt Manager"
#define MyAppVersion "1.2"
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
; Единая корневая папка Basalt: программа — в подпаке manager (движок, модели
; и состояние менеджер кладёт в подпаки engine / models / state той же папки;
; см. rust/panel/src/paths.rs). Каталог можно изменить на странице мастера.
DefaultDirName={localappdata}\Basalt\manager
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
en.UninstallStateQ=Also delete the program's settings?%n%nYes — delete the settings.%nNo — keep the settings (they will be restored on reinstall).
ru.UninstallStateQ=Удалить также настройки программы?%n%nДа — удалить настройки.%nНет — сохранить настройки (при переустановке они будут восстановлены).
en.UninstallModelsQ=Delete the models folder (installed .basalt files)?%n%nYes — delete the models.%nNo — keep the models.
ru.UninstallModelsQ=Удалить папку с моделями (установленные .basalt)?%n%nДа — удалить модели.%nНет — сохранить модели.
en.UninstallEngineQ=Delete the Basalt engine (its folder)?%n%nYes — delete the engine with all its contents.%nNo — keep the engine.
ru.UninstallEngineQ=Удалить движок Basalt (папку с движком)?%n%nДа — удалить движок со всем содержимым.%nНет — сохранить движок.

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
  if LoadStringFromFile(ExpandConstant('{localappdata}\Basalt\state\server.pid'), PidText) then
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

// Достаёт строковое значение ключа из JSON-текста (минимально: пути не содержат
// экранированных кавычек). Пустая строка — ключа нет. Экранированные \\ и \"
// раскрываются в \ и ". Строки в Inno Pascal Script — индексация с 1.
function JsonStr(const S, Key: string): string;
var
  i: Integer;
  c: string;
  R: string;
begin
  Result := '';
  i := Pos('"' + Key + '"', S);
  if i = 0 then Exit;
  i := i + Length(Key) + 2;
  while (i <= Length(S)) and (Copy(S, i, 1) <> ':') do Inc(i);
  if i > Length(S) then Exit;
  Inc(i);
  while (i <= Length(S)) and ((Copy(S, i, 1) = ' ') or (Copy(S, i, 1) = #9) or
    (Copy(S, i, 1) = #10) or (Copy(S, i, 1) = #13)) do Inc(i);
  if (i > Length(S)) or (Copy(S, i, 1) <> '"') then Exit;
  Inc(i);
  R := '';
  while i <= Length(S) do begin
    c := Copy(S, i, 1);
    if c = '\' then begin
      Inc(i);
      if i <= Length(S) then begin
        c := Copy(S, i, 1);
        if (c = '\') or (c = '"') or (c = '/') then
          R := R + c
        else if c = 't' then
          R := R + #9
        else if c = 'n' then
          R := R + #13#10
        else begin
          R := R + '\';
          R := R + c;
        end;
        Inc(i);
      end;
    end else if c = '"' then
      Break
    else begin
      R := R + c;
      Inc(i);
    end;
  end;
  Result := R;
end;

// Удаление: как у BasaltManager.exe --uninstall — спросить про настройки,
// модели и движок; логи чистятся всегда и без вопроса (чисто служебные
// файлы); конфиги клиентов не трогаем никогда. Штатный uninstall Inno эти
// каталоги не удаляет (это не его файлы), поэтому уборка здесь. Актуальные
// папки движка/моделей берём из settings.json (engine_dir / models_dir); без
// ключей — дефолты: подпаки engine и models единой папки Basalt. Вместе с
// движком чистим кэш vision в %TEMP% (basalt-vision-*).
// Синтаксис проверен iscc 6.7: MB_YESNO/IDYES (Windows-стиль), DelTree,
// DirExists, CurUninstallStepChanged/usPostUninstall. В тихом режиме
// (/<silent>) MsgBox не показывается — уборка пропускается (безопасно).
// Тексты вопросов — через {cm:...} ([CustomMessages]): en и ru.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  StateDir, ModelsDir, EngineDir, SettingsFile, TmpDir, TmpStr, BasaltRoot: string;
  Json: AnsiString; // LoadStringFromFile в Unicode Inno Setup 6 требует AnsiString
  ExecCode: Integer;
  StateDel, ModelsDel, EngineDel: Boolean;
begin
  if CurUninstallStep = usUninstall then begin
    KillBasaltProcesses;
  end;
  if CurUninstallStep <> usPostUninstall then
    Exit;
  StateDir := ExpandConstant('{localappdata}\Basalt\state');

  // Актуальные папки движка и моделей — из settings.json; дефолты, если ключей
  // нет. По умолчанию всё лежит в единой папке Basalt; движок и модели —
  // соседние подпаки, поэтому снос движка не задевает модели.
  EngineDir := ExpandConstant('{localappdata}\Basalt\engine');
  ModelsDir := ExpandConstant('{localappdata}\Basalt\models');
  SettingsFile := StateDir + '\settings.json';
  if LoadStringFromFile(SettingsFile, Json) then begin
    TmpStr := JsonStr(String(Json), 'engine_dir');
    if TmpStr <> '' then
      EngineDir := TmpStr;
    TmpStr := JsonStr(String(Json), 'models_dir');
    if TmpStr <> '' then
      ModelsDir := TmpStr;
  end;

  // Логи чистим всегда и без вопроса — чисто служебные файлы (server.log);
  // настройки удаляются по ответу. DelTree с маской стирает файлы в каталоге.
  DelTree(StateDir + '\*.log', False, True, False);
  // Настройки
  StateDel := MsgBox(ExpandConstant('{cm:UninstallStateQ}'),
    mbConfirmation, MB_YESNO) = IDYES;
  if StateDel then
    DelTree(StateDir, True, True, True);
  // Модели. Нет папки — удалять нечего: считаем шаг выполненным, чтобы
  // корень мог убраться, если с остальным тоже покончено.
  ModelsDel := True;
  if DirExists(ModelsDir) then begin
    ModelsDel := MsgBox(ExpandConstant('{cm:UninstallModelsQ}'),
      mbConfirmation, MB_YESNO) = IDYES;
    if ModelsDel then
      DelTree(ModelsDir, True, True, True);
  end;
  // Движок (+ кэш vision в %TEMP%)
  EngineDel := True;
  if DirExists(EngineDir) then begin
    EngineDel := MsgBox(ExpandConstant('{cm:UninstallEngineQ}'),
      mbConfirmation, MB_YESNO) = IDYES;
    if EngineDel then begin
      DelTree(EngineDir, True, True, True);
      TmpDir := ExpandConstant('{tmp}');
      Exec(ExpandConstant('{cmd}'),
        '/c for /d %D in ("' + TmpDir + '\basalt-vision-*") do rmdir /s /q "%D"',
        '', SW_HIDE, ewWaitUntilTerminated, ExecCode);
    end;
  end;
  // Корневая папка Basalt — единый контейнер для всего. Убираем её только если
  // вычистили всё под ней: все три ответа «да» (папку программы Inno снимает
  // сам). Тогда внутри не остаётся ничего — убираем и корень, на диске не
  // останется следов.
  if StateDel and ModelsDel and EngineDel then begin
    BasaltRoot := ExpandConstant('{localappdata}\Basalt');
    if DirExists(BasaltRoot) then
      DelTree(BasaltRoot, True, True, True);
  end;
  // Ярлык, созданный кнопкой «Ярлык» в настройках менеджера: он лежит прямо
  // в меню «Пуск» (Programs\Basalt Manager.lnk), а не в группе, которую
  // создаёт Inno, — штатное удаление его не трогает. Убираем и его, чтобы
  // после удаления в системе не оставалось следов.
  if FileExists(ExpandConstant('{autoprograms}\Basalt Manager.lnk')) then
    DeleteFile(ExpandConstant('{autoprograms}\Basalt Manager.lnk'));
end;