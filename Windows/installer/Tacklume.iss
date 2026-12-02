#define AppRelease "2.0.0"

[Setup]
AppId={{4FA1D5D1-F944-42C8-96F4-FBFE8CF2B91E}
AppName=Tacklume
AppVersion={#AppRelease}
DefaultDirName={localappdata}\Programs\Tacklume
DefaultGroupName=Tacklume
DisableWelcomePage=no
DisableDirPage=no
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
OutputBaseFilename=Tacklume-{#AppRelease}-Setup-x64
SetupIconFile=..\apps\desktop\assets\Tacklume.ico
UninstallDisplayIcon={app}\Tacklume.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=classic
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "brand-panel.bmp"; Flags: dontcopy
Source: "..\dist\Tacklume.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Tacklume"; Filename: "{app}\Tacklume.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\Tacklume"; Filename: "{app}\Tacklume.exe"; WorkingDir: "{app}"; Check: DesktopShortcutSelected

[Run]
Filename: "{app}\Tacklume.exe"; Description: "完成后启动 Tacklume"; Flags: nowait postinstall skipifsilent unchecked

[Code]
const
  Ink = $3C2317;
  Muted = $7B6457;
  Blue = $CB5628;
  PaleBlue = $FEF9F7;
  GreenTint = $F5F8EE;
  GreenInk = $576D1C;

var
  Heading, Subtitle, DirectoryLabel, Activity, Footer: TNewStaticText;
  Steps: array[0..3] of TNewStaticText;
  Cards: array[0..1] of TPanel;
  QuickStart: TPanel;
  DesktopShortcut: TNewCheckBox;

function DesktopShortcutSelected: Boolean;
begin
  Result := Assigned(DesktopShortcut) and DesktopShortcut.Checked;
end;

function TextLine(Parent: TWinControl; const Caption: String;
  X, Y, Size, Color: Integer; Bold: Boolean): TNewStaticText;
begin
  Result := TNewStaticText.Create(WizardForm);
  Result.Parent := Parent;
  Result.Left := ScaleX(X);
  Result.Top := ScaleY(Y);
  Result.Caption := Caption;
  Result.Font.Name := 'Microsoft YaHei UI';
  Result.Font.Size := Size;
  Result.Font.Color := Color;
  if Bold then Result.Font.Style := [fsBold];
end;

procedure Place(Control: TControl; X, Y, Width, Height: Integer);
begin
  Control.SetBounds(ScaleX(X), ScaleY(Y), ScaleX(Width), ScaleY(Height));
end;

function Card(X, Y, Width, Height, Color: Integer): TPanel;
begin
  Result := TPanel.Create(WizardForm);
  Result.Parent := WizardForm;
  Result.BevelOuter := bvNone;
  Result.Color := Color;
  Place(Result, X, Y, Width, Height);
end;

procedure InitializeWizard;
var
  Art: TBitmapImage;
  Divider: TPanel;
  LabelText: TNewStaticText;
begin
  if WizardSilent then Exit;
  WizardForm.Caption := 'Tacklume 2.0 安装程序';
  WizardForm.ClientWidth := ScaleX(746);
  WizardForm.ClientHeight := ScaleY(444);
  WizardForm.Color := clWhite;
  WizardForm.OuterNotebook.Hide;
  WizardForm.Bevel.Hide;

  ExtractTemporaryFile('brand-panel.bmp');
  Art := TBitmapImage.Create(WizardForm);
  Art.Parent := WizardForm;
  Art.Bitmap.LoadFromFile(ExpandConstant('{tmp}\brand-panel.bmp'));
  Art.Stretch := True;
  Place(Art, 0, 0, 246, 444);

  Steps[0] := TextLine(WizardForm, '01  欢迎', 282, 37, 10, Muted, False);
  Steps[1] := TextLine(WizardForm, '02  安装选项', 385, 37, 10, Muted, False);
  Steps[2] := TextLine(WizardForm, '03  安装中', 490, 37, 10, Muted, False);
  Steps[3] := TextLine(WizardForm, '04  完成', 596, 37, 10, Muted, False);
  Heading := TextLine(WizardForm, '', 281, 89, 24, Ink, True);
  Subtitle := TextLine(WizardForm, '', 283, 143, 11, Muted, False);

  Cards[0] := Card(282, 205, 209, 90, PaleBlue);
  LabelText := TextLine(Cards[0], '截图与标注', 16, 17, 12, Blue, True);
  LabelText := TextLine(Cards[0], '框选、长截图与序号', 16, 51, 10, Ink, False);
  Cards[1] := Card(501, 205, 209, 90, PaleBlue);
  LabelText := TextLine(Cards[1], '贴图与识别', 16, 17, 12, Blue, True);
  LabelText := TextLine(Cards[1], '桌面贴图与本地 OCR', 16, 51, 10, Ink, False);

  DirectoryLabel := TextLine(WizardForm, '安装位置', 282, 199, 11, Ink, True);
  WizardForm.DirEdit.Parent := WizardForm;
  WizardForm.DirEdit.Font.Name := 'Microsoft YaHei UI';
  WizardForm.DirEdit.Font.Size := 10;
  Place(WizardForm.DirEdit, 282, 229, 329, 33);
  WizardForm.DirBrowseButton.Parent := WizardForm;
  WizardForm.DirBrowseButton.Caption := '浏览…';
  Place(WizardForm.DirBrowseButton, 619, 227, 91, 34);
  DesktopShortcut := TNewCheckBox.Create(WizardForm);
  DesktopShortcut.Parent := WizardForm;
  DesktopShortcut.Caption := '创建桌面快捷方式';
  Place(DesktopShortcut, 282, 282, 428, 27);

  WizardForm.ProgressGauge.Parent := WizardForm;
  Place(WizardForm.ProgressGauge, 282, 232, 428, 16);
  Activity := TextLine(WizardForm, '正在写入程序文件和开始菜单快捷方式', 282, 265, 10, Muted, False);

  QuickStart := Card(282, 205, 428, 70, GreenTint);
  LabelText := TextLine(QuickStart, 'Ctrl + Shift + F12', 18, 20, 14, GreenInk, True);
  LabelText := TextLine(QuickStart, '默认截图快捷键', 219, 23, 11, GreenInk, False);
  WizardForm.RunList.Parent := WizardForm;
  Place(WizardForm.RunList, 282, 290, 428, 36);

  Divider := Card(282, 354, 428, 1, $F0E9E4);
  Footer := TextLine(WizardForm, 'Tacklume 2.0  /  Windows x64', 282, 388, 9, Muted, False);

  Place(WizardForm.BackButton, 428, 374, 76, 37);
  Place(WizardForm.CancelButton, 513, 374, 76, 37);
  Place(WizardForm.NextButton, 600, 374, 110, 37);
end;

procedure CurPageChanged(CurPageID: Integer);
var
  Step, Index: Integer;
begin
  if WizardSilent then Exit;
  Step := 2;
  case CurPageID of
    wpWelcome: Step := 0;
    wpSelectDir: Step := 1;
    wpFinished: Step := 3;
  end;
  for Index := 0 to 3 do
    if Index = Step then begin
      Steps[Index].Font.Style := [fsBold];
      Steps[Index].Font.Color := Blue;
    end else begin
      Steps[Index].Font.Style := [];
      Steps[Index].Font.Color := Muted;
    end;

  Cards[0].Visible := Step = 0;
  Cards[1].Visible := Step = 0;
  DirectoryLabel.Visible := Step = 1;
  WizardForm.DirEdit.Visible := Step = 1;
  WizardForm.DirBrowseButton.Visible := Step = 1;
  DesktopShortcut.Visible := Step = 1;
  WizardForm.ProgressGauge.Visible := Step = 2;
  Activity.Visible := Step = 2;
  QuickStart.Visible := Step = 3;
  WizardForm.RunList.Visible := Step = 3;
  WizardForm.BackButton.Visible := Step = 1;
  WizardForm.CancelButton.Visible := Step < 2;
  WizardForm.NextButton.Visible := Step <> 2;
  WizardForm.BackButton.Caption := '返回';
  WizardForm.CancelButton.Caption := '取消';

  case Step of
    0: begin
      Heading.Caption := '欢迎使用 Tacklume';
      Subtitle.Caption := '轻量截图、标注与桌面贴图。';
      WizardForm.NextButton.Caption := '配置安装';
    end;
    1: begin
      Heading.Caption := '安装选项';
      Subtitle.Caption := '仅为当前用户安装。';
      WizardForm.NextButton.Caption := '立即安装';
    end;
    2: begin
      Heading.Caption := '正在安装';
      Subtitle.Caption := '安装完成后即可从开始菜单打开。';
    end;
    3: begin
      Heading.Caption := '安装完成';
      Subtitle.Caption := 'Tacklume 已准备就绪。';
      WizardForm.NextButton.Caption := '完成';
    end;
  end;
end;
