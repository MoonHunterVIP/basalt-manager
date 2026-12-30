; Basalt Manager — установщик Windows (версия 2.0, Inno Setup 6.6+).
;
; Решения (сборка — tools/build-installer-windows.sh, Inno Setup 6.7.4):
;   * exe — BasaltManager.exe, установщик — BasaltManager-Setup.exe;
;   * {app} — КОРЕНЬ Basalt, его спрашивает страница «Выбор папки»; по умолчанию
;     %LOCALAPPDATA%\Programs\Basalt (так же кладут свои данные обычные
;     пользовательские приложения). Внутри корня: manager (программа),
;     engine (движок), models (модели), state (настройки и журнал). Тот же
;     корень считает и само приложение: paths.rs::win_basalt_root видит, что exe
;     лежит в ...\manager, и берёт родителя, поэтому пути установщика и
;     менеджера не могут разъехаться;
;   * апгрейд с 1.2: та ставила программу в %LOCALAPPDATA%\Basalt\manager, и там
;     же лежали engine/models/state. InitializeWizard срезает хвост \manager у
;     прошлого {app} — корень остаётся прежним, настройки и модели на месте;
;   * запись Uninstall — штатная ветка Inno {AppId}_is1; BasaltManager.exe
;     --uninstall снимает и её (install.rs, WIN_INNO_UNINSTALL_KEY) — оба пути
;     удаления оставляют систему чистой. GUID менять только вместе с install.rs;
;   * задачи — на одной странице: «Автозапуск», «Запустить Basalt Manager» и
;     «Прочитать README» (последние две сняты по умолчанию). Запуск и README
;     делает [Code] в ssPostInstall по WizardIsTaskSelected: [Run]-записи с postinstall
;     дали бы второй набор флажков на финальной странице;
;   * удаление — один диалог с тремя флажками В НАЧАЛЕ (InitializeUninstall), а
;     не три вопроса в конце: пользователь видит, что будет удалено, до того как
;     что-либо стёрто. Дальше всё сносится молча. Логи (server.log) удаляются
;     всегда: это служебные файлы. В тихом режиме диалога нет — настройки,
;     модели и движок остаются нетронутыми;
;   * актуальные папки движка и моделей берутся из settings.json (engine_dir /
;     models_dir), дефолт — подпапки engine и models того же корня;
;   * визуал — WizardStyle=modern dynamic: белые страницы при светлой теме
;     Windows и тёмные при тёмной, шрифт и отступы современные (WizardSizePercent
;     по умолчанию 120% — под него и нарисован арт). Картинка мастера 656×1256
;     и маленькая 176×176 — с запасом под 250% DPI (Inno держит пропорции
;     164:314 и уменьшает лишнее). Генератор арта: tools/gen-installer-art.rs;
;   * порядок страниц: «Добро пожаловать» (DisableWelcomePage=no — иначе большая
;     картинка показалась бы только на финальной странице) → «Что устанавливается»
;     (InfoBeforeFile) → задачи → выбор папки (DisableDirPage=no: корень можно
;     выбрать и при обновлении) → готовность → установка → готово;
;   * диалог удаления сделан на CreateCustomForm (в 6.6+ размер задаётся в
;     аргументах функции, ClientWidth/ClientHeight после создания только для
;     чтения), центрируется по экрану через Position := poScreenCenter.
;
; Файл с BOM: без него iscc читает .iss как ANSI, и кириллица в текстах
; инструментов превращается в кракозябры (ср. rust/panel/src/i18n.rs).
; Формат AppId: «{{» — экранированная скобка Inno, закрывающая — скобка GUID.

#define MyAppName "Basalt Manager"
#define MyAppVersion "2.0"
#define MyAppExeName "BasaltManager.exe"
; Фиксированный GUID: --uninstall приложения снимает и эту запись Uninstall.
; Менять только вместе с install.rs (WIN_INNO_UNINSTALL_KEY).
#define MyAppId "{{E4A33C4C-4696-4901-AFE9-F00594EF4A55}"
; Подпапка программы внутри корня: её ждёт win_basalt_root и ярлыки.
#define MyAppSubdir "manager"

[Setup]
AppId={#MyAppId}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher=Basalt
; Корень Basalt (см. шапку файла): программа — в подпапке manager, движок, модели
; и состояние менеджер кладёт в соседние подпапки engine / models / state.
DefaultDirName={localappdata}\Programs\Basalt
; Страница папки нужна всегда, а не только при первой установке: пользователь в
; любой момент выбирает, где лежит корень Basalt (в нём потом живут engine/models).
DisableDirPage=no
; Стартовое окно: без страницы «Добро пожаловать» мастер начинается с dry
; страницы «Что устанавливается», а большая картинка (wizard.bmp) вообще
; появилась бы только на финальной странице. Включаем Welcome — он с картинкой.
DisableWelcomePage=no
DisableProgramGroupPage=yes
DefaultGroupName={#MyAppName}
PrivilegesRequired=lowest
OutputDir=../dist
OutputBaseFilename=BasaltManager-Setup
SetupIconFile=art\icon.ico
; modern dynamic: белые страницы при светлой теме Windows, тёмные при тёмной.
; Картинки мастера (656×1256 и 176×176) нарисованы с запасом под 250% DPI:
; Inno держит пропорции 164:314 и сам уменьшает лишнее. Генератор арта —
; tools/gen-installer-art.rs.
WizardStyle=modern dynamic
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
; Windows извлекает логотип из его MainIcon-ресурса (icon.rc id 1).
UninstallDisplayIcon={app}\{#MyAppSubdir}\{#MyAppExeName}

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
; Все три флажка — на странице задач. Подписи максимально короткие: на этой
; странице они умещаются и при длинном русском тексте.
Name: "autostart"; Description: "{cm:AutostartTask}"
Name: "launch"; Description: "{cm:LaunchTask}"; Flags: unchecked
Name: "readme"; Description: "{cm:ReadmeTask}"; Flags: unchecked

[CustomMessages]
en.AutostartTask=Autostart
ru.AutostartTask=Автозапуск
en.LaunchTask=Start Basalt Manager
ru.LaunchTask=Запустить Basalt Manager
en.ReadmeTask=Read the README
ru.ReadmeTask=Прочитать README
; Диалог удаления (см. [Code]): заголовок окна, вопрос, три флажка, кнопки.
en.UninstallTitle=Uninstall {#MyAppName}
ru.UninstallTitle=Удаление {#MyAppName}
en.UninstallHeading=What should be deleted along with the program?
ru.UninstallHeading=Что удалить вместе с программой?
en.UninstallNote=The program itself and its shortcut are removed in any case; log files are always removed.
ru.UninstallNote=Сама программа и её ярлык удаляются в любом случае; журналы удаляются всегда.
en.UninstallChkState=Delete settings (settings.json and the state folder)
ru.UninstallChkState=Удалить настройки (settings.json и папку state)
en.UninstallChkModels=Delete the models folder (installed .basalt files)
ru.UninstallChkModels=Удалить папку с моделями (установленные файлы .basalt)
en.UninstallChkEngine=Delete the Basalt engine (its folder and the vision cache)
ru.UninstallChkEngine=Удалить движок Basalt (папку с движком и кэш vision)
en.UninstallNextBtn=Continue
ru.UninstallNextBtn=Продолжить
en.CancelBtn=Cancel
ru.CancelBtn=Отмена

[Files]
Source: "dist\{#MyAppExeName}"; DestDir: "{app}\{#MyAppSubdir}"; DestName: "{#MyAppExeName}"; Flags: ignoreversion
; WebView2Loader.dll рядом с exe: на gnu-цели ссылка на него динамическая
; (требование Microsoft: learn.microsoft.com/edge/webview2/concepts/distribution)
Source: "dist\WebView2Loader.dll"; DestDir: "{app}\{#MyAppSubdir}"; DestName: "WebView2Loader.dll"; Flags: ignoreversion
; README — в корень Basalt, рядом с папками manager/engine/models: его открывает
; задача «Прочитать README». Флаг isreadme НЕ ставим: он добавляет флажок на
; финальную страницу, а у нас уже есть задача на странице задач.
Source: "..\README.md"; DestDir: "{app}"; DestName: "README.md"; Flags: ignoreversion
Source: "..\README.ru.md"; DestDir: "{app}"; DestName: "README.ru.md"; Flags: ignoreversion

[Registry]
; Автозапуск: uninsdeletevalue снимает значение при УДАЛЕНИИ (deletevalue —
; это флаг установки «снять старое значение перед записью», при удалении он
; ничего не даёт — значение оставалось в Run и висло после удаления);
; приложение (BasaltManager.exe --uninstall) снимает его же — паритет
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#MyAppName}"; ValueData: """{app}\{#MyAppSubdir}\{#MyAppExeName}"" --no-browser"; Tasks: autostart; Flags: uninsdeletevalue

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppSubdir}\{#MyAppExeName}"; WorkingDir: "{app}\{#MyAppSubdir}"

[Code]
// ---------------------------------------------------------------- установка

// Апгрейд с 1.2: Inno подставляет прошлый {app}, а в 1.2 это был каталог
// программы (... \Basalt\manager). 2.0 ждёт в {app} корень, иначе получилась бы
// вложенная папка manager\manager, а старые настройки и модели остались бы в
// стороне. Срезаем хвост \manager — корень совпадает с прежним.
function StripTrailingManager(const S: string): string;
var
  P: Integer;
  Tail: string;
begin
  Result := S;
  Tail := '\manager';
  P := Length(S) - Length(Tail) + 1;
  if (P > 1) and (CompareText(Copy(S, P, Length(S)), Tail) = 0) then
    Result := Copy(S, 1, P - 1);
end;

procedure InitializeWizard;
var
  Dir, Fixed: string;
begin
  Dir := WizardForm.DirEdit.Text;
  Fixed := StripTrailingManager(Dir);
  if Fixed <> Dir then
    WizardForm.DirEdit.Text := Fixed;
end;

// Задачи «Запустить Basalt Manager» и «Прочитать README»: флажки лежат на
// странице задач (см. [Tasks]), поэтому [Run] с postinstall не используется —
// он нарисовал бы второй набор флажков на финальной странице. Здесь установка
// уже завершена, файлы на диске.
procedure CurStepChanged(CurStep: TSetupStep);
var
  Code: Integer;
  Readme: string;
begin
  if CurStep <> ssPostInstall then
    Exit;
  if WizardIsTaskSelected('launch') then
    Exec(ExpandConstant('{app}\{#MyAppSubdir}\{#MyAppExeName}'), '', '',
      SW_SHOWNORMAL, ewNoWait, Code);
  if WizardIsTaskSelected('readme') then begin
    // Язык мастера решает, какой README открывать; если его нет — второй.
    if ActiveLanguage = 'ru' then
      Readme := ExpandConstant('{app}\README.ru.md')
    else
      Readme := ExpandConstant('{app}\README.md');
    if not FileExists(Readme) then
      Readme := ExpandConstant('{app}\README.md');
    // .md может быть не ассоциирован ни с чем: тогда открываем Блокнот.
    if not ShellExec('open', Readme, '', '', SW_SHOWNORMAL, ewNoWait, Code) then
      Exec(ExpandConstant('{sys}\notepad.exe'), '"' + Readme + '"', '',
        SW_SHOWNORMAL, ewNoWait, Code);
  end;
end;

// ---------------------------------------------------------------- удаление

// Гасим Basalt Manager и его сервер ПЕРЕД удалением файлов: у запущенного
// процесса exe занят, и Inno при удалении не успевает его удалить — папка
// установки оставалась, потому что программа работала в фоне (трей/автозапуск).
// Inno сам приложения при удалении не закрывает (CloseApplications работает
// только при установке), поэтому taskkill здесь. Вызывается из usUninstall —
// этот момент наступает уже ПОСЛЕ подтверждения пользователя и до удаления.
procedure KillBasaltProcesses(StateDir: string);
var
  PidText: AnsiString; // LoadStringFromFile принимает именно AnsiString
  Pid: string;
  Code: Integer;
begin
  // менеджер: по имени образа (pid из manager.json может устареть).
  // ewWaitUntilTerminated: следующий taskkill и удаление exe должны начаться
  // только когда процесс действительно завершён.
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM BasaltManager.exe', '',
    SW_HIDE, ewWaitUntilTerminated, Code);
  // сервер Basalt: дерево процессов по pid из server.pid (как делает
  // BasaltManager.exe --uninstall)
  if LoadStringFromFile(StateDir + '\server.pid', PidText) then
  begin
    Pid := Trim(String(PidText));
    // в файле может быть мусор или pid устаревшего процесса: слушаем только
    // числовые значения (StrToIntDef возвращает 0, если строка не число)
    if StrToIntDef(Pid, 0) > 0 then
      Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /T /PID ' + Pid, '',
        SW_HIDE, ewWaitUntilTerminated, Code);
  end;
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

// Каталог state у этого экземпляра: у установок 2.0 это {app}\state; у копий,
// поставленных 1.2 ({app} = ...\Basalt\manager), — ...\Basalt\state. Ищем
// известный каталог, а не гадаем: дефолт — рядом с программой.
function FindStateDir: string;
var
  C: string;
begin
  C := ExpandConstant('{app}\state');
  if DirExists(C) then
  begin
    Result := C;
    Exit;
  end;
  C := ExpandConstant('{localappdata}\Programs\Basalt\state');
  if DirExists(C) then
  begin
    Result := C;
    Exit;
  end;
  C := ExpandConstant('{localappdata}\Basalt\state');
  if DirExists(C) then
  begin
    Result := C;
    Exit;
  end;
  Result := ExpandConstant('{app}\state');
end;

// Что удалять помимо программы: ответы диалога AskCleanup. По умолчанию —
// ничего: сносить модели или настройки без запроса нельзя.
var
  DelState, DelModels, DelEngine: Boolean;

// Один диалог с тремя флажками вместо трёх вопросов в конце удаления: решение
// видно ДО того, как с диска что-то исчезло. CreateCustomForm — единственный
// способ добавить свой диалог в деинсталлятор (страницы мастера через
// CreateCustomPage в режиме удаления недоступны). Форма центрируется на экране
// сама: WizardForm в этот момент ещё не создан.
function AskCleanup: Boolean;
var
  Form: TSetupForm;
  Heading, Note: TNewStaticText;
  ChkState, ChkModels, ChkEngine: TNewCheckBox;
  NextBtn, CancelBtn: TNewButton;
  Y: Integer;
begin
  Result := False;
  Form := CreateCustomForm(560, 296, False, False);
  try
    Form.Position := poScreenCenter;
    Form.Caption := ExpandConstant('{cm:UninstallTitle}');

    Heading := TNewStaticText.Create(Form);
    Heading.Parent := Form;
    Heading.Caption := ExpandConstant('{cm:UninstallHeading}');
    Heading.Font.Style := [fsBold];
    Heading.AutoSize := True;
    Heading.Left := ScaleX(16);
    Heading.Top := ScaleY(14);

    Note := TNewStaticText.Create(Form);
    Note.Parent := Form;
    Note.Caption := ExpandConstant('{cm:UninstallNote}');
    Note.AutoSize := True;
    Note.Left := ScaleX(16);
    Note.Top := Heading.Top + Heading.Height + ScaleY(6);

    Y := Note.Top + Note.Height + ScaleY(16);
    ChkState := TNewCheckBox.Create(Form);
    ChkState.Parent := Form;
    ChkState.Caption := ExpandConstant('{cm:UninstallChkState}');
    ChkState.Left := ScaleX(20);
    ChkState.Top := Y;
    ChkState.Width := Form.ClientWidth - ScaleX(40);
    ChkState.Height := ScaleY(19);
    ChkState.Checked := False;

    ChkModels := TNewCheckBox.Create(Form);
    ChkModels.Parent := Form;
    ChkModels.Caption := ExpandConstant('{cm:UninstallChkModels}');
    ChkModels.Left := ChkState.Left;
    ChkModels.Top := ChkState.Top + ChkState.Height + ScaleY(8);
    ChkModels.Width := ChkState.Width;
    ChkModels.Height := ChkState.Height;
    ChkModels.Checked := False;

    ChkEngine := TNewCheckBox.Create(Form);
    ChkEngine.Parent := Form;
    ChkEngine.Caption := ExpandConstant('{cm:UninstallChkEngine}');
    ChkEngine.Left := ChkState.Left;
    ChkEngine.Top := ChkModels.Top + ChkModels.Height + ScaleY(8);
    ChkEngine.Width := ChkState.Width;
    ChkEngine.Height := ChkState.Height;
    ChkEngine.Checked := False;

    NextBtn := TNewButton.Create(Form);
    NextBtn.Parent := Form;
    NextBtn.Caption := ExpandConstant('{cm:UninstallNextBtn}');
    NextBtn.Width := ScaleX(88);
    NextBtn.Height := ScaleY(23);
    NextBtn.Left := Form.ClientWidth - ScaleX(88 + 88 + 8 + 16);
    NextBtn.Top := Form.ClientHeight - ScaleY(23 + 16);
    NextBtn.ModalResult := mrOk;
    NextBtn.Default := True;

    CancelBtn := TNewButton.Create(Form);
    CancelBtn.Parent := Form;
    CancelBtn.Caption := ExpandConstant('{cm:CancelBtn}');
    CancelBtn.Width := ScaleX(88);
    CancelBtn.Height := ScaleY(23);
    CancelBtn.Left := Form.ClientWidth - ScaleX(88 + 16);
    CancelBtn.Top := NextBtn.Top;
    CancelBtn.ModalResult := mrCancel;
    CancelBtn.Cancel := True;

    Form.ActiveControl := NextBtn;
    if Form.ShowModal() = mrOk then begin
      DelState := ChkState.Checked;
      DelModels := ChkModels.Checked;
      DelEngine := ChkEngine.Checked;
      Result := True;
    end;
  finally
    Form.Free();
  end;
end;

// Диалог выбора — самое первое, что видит пользователь при удалении (до
// штатного подтверждения Inno). В тихом режиме вопросов нет: удаляются только
// файлы программы и журналы, настройки/модели/движок остаются.
function InitializeUninstall(): Boolean;
begin
  DelState := False;
  DelModels := False;
  DelEngine := False;
  if WizardSilent then
  begin
    Result := True;
    Exit;
  end;
  Result := AskCleanup;
end;

// Собственно уборка (см. шапку файла): программы и ярлыка Inno снимает сам,
// здесь — состояние, модели, движок и корень, если под ним больше ничего нет.
// Логи чистятся всегда и без вопроса; конфиги клиентов не трогаем никогда.
// Синтаксис выверен tools/iss-check.py и по документации Inno Setup 6.7:
// mrOk/mrCancel, DelTree, DirExists, CurUninstallStepChanged. Тексты диалога —
// через {cm:...} ([CustomMessages]).
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  StateDir, ModelsDir, EngineDir, Root, Val: string;
  Json: AnsiString; // LoadStringFromFile в Unicode Inno Setup 6 требует AnsiString
  ExecCode: Integer;
  ModelsGone, EngineGone: Boolean;
begin
  if CurUninstallStep = usUninstall then begin
    KillBasaltProcesses(FindStateDir);
    Exit;
  end;
  if CurUninstallStep <> usPostUninstall then
    Exit;

  StateDir := FindStateDir;
  // Корень Basalt — родитель каталога state: у установок 2.0 это {app}, у копий
  // 1.2 — ...\Basalt. Движок и модели — соседние подпапки корня, поэтому снос
  // движка не задевает модели.
  Root := ExtractFileDir(StateDir);
  EngineDir := Root + '\engine';
  ModelsDir := Root + '\models';
  // Актуальные папки — из settings.json, если пользователь менял их в панели.
  if LoadStringFromFile(StateDir + '\settings.json', Json) then begin
    Val := JsonStr(String(Json), 'engine_dir');
    if Val <> '' then
      EngineDir := Val;
    Val := JsonStr(String(Json), 'models_dir');
    if Val <> '' then
      ModelsDir := Val;
  end;

  // Логи чистим всегда и без вопроса — чисто служебные файлы (server.log);
  // DelTree с маской стирает файлы в каталоге.
  DelTree(StateDir + '\*.log', False, True, False);
  // Настройки
  if DelState and DirExists(StateDir) then
    DelTree(StateDir, True, True, True);
  // Модели: нет папки — считать убранной (удалять нечего, и корень тогда можно
  // подчистить).
  ModelsGone := not DirExists(ModelsDir);
  if DelModels and DirExists(ModelsDir) then begin
    DelTree(ModelsDir, True, True, True);
    ModelsGone := True;
  end;
  // Движок (+ кэш vision в %TEMP%)
  EngineGone := not DirExists(EngineDir);
  if DelEngine and DirExists(EngineDir) then begin
    DelTree(EngineDir, True, True, True);
    EngineGone := True;
    // Кэш vision создаёт сам движок в %TEMP% пользователя (env::temp_dir),
    // поэтому чистим именно %TEMP%, а не служебную папку инсталлятора.
    Exec(ExpandConstant('{cmd}'),
      '/c for /d %D in ("%TEMP%\basalt-vision-*") do rmdir /s /q "%D"',
      '', SW_HIDE, ewWaitUntilTerminated, ExecCode);
  end;
  // Корневая папка Basalt — единый контейнер: убираем её, только если под ней
  // ничего не осталось (папку программы Inno снимает сам). Тогда на диске не
  // остаётся следов программы.
  if DelState and ModelsGone and EngineGone then
    if DirExists(Root) then
      DelTree(Root, True, True, True);
  // Ярлык, созданный кнопкой «Ярлык» в настройках менеджера: он лежит прямо
  // в меню «Пуск» (Programs\Basalt Manager.lnk), а не в группе, которую
  // создаёт Inno, — штатное удаление его не трогает. Убираем и его.
  if FileExists(ExpandConstant('{autoprograms}\Basalt Manager.lnk')) then
    DeleteFile(ExpandConstant('{autoprograms}\Basalt Manager.lnk'));
end;
