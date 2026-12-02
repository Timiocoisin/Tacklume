<p align="center"><img src="../docs/images/logo.png" width="104" height="104" alt="Tacklume 图标"></p>

<h1 align="center">Tacklume</h1>
<p align="center"><strong>Capture. Pin. Simplify.</strong></p>
<p align="center">面向 Windows 的轻量截图与贴图工具。</p>

## 下载与安装

支持 Windows 10/11 x64。安装版默认仅为当前用户安装，提供开始菜单入口和卸载程序。便携版解压或下载后可直接运行。

| 下载 | 用途 |
| --- | --- |
| [Tacklume-2.0.0-Setup-x64.exe][setup] | 四页安装向导，可选择安装路径、桌面快捷方式和安装后启动 |
| [Tacklume.exe][portable] | 免安装便携版 |
| [v2.0.0 发布说明][release] | 更新内容和发布文件 |

安装包和便携版均未进行代码签名。启动后按 **Ctrl+Shift+F12** 开始截图，也可以从托盘或悬浮球启动。

![Tacklume 2.0 四页安装界面设计图](installer/Tacklume-2.0-Installer-Design.png)

## 功能

- **区域截图**：拖动框选（支持跨屏），移动选区或调整边缘。选区显示像素尺寸，方向键移动 1 像素，Shift + 方向键收缩对应边，Ctrl + 方向键扩展对应边。选区上滚轮可缩放。按 R / Shift + R 可前后浏览当前进程内的最近选区。
- **窗口和当前屏幕**：进入截图后，悬停高亮鼠标下方最上层窗口，移到空白桌面时高亮当前屏幕。按住 Shift 可随时切换为整屏高亮，单击确认。按 F 或 Ctrl + A 可选中鼠标所在的显示器，再按一次 Ctrl + A 选中全部显示器。
- **控件定位**：未选区时按 Tab 切换窗口与控件，Ctrl + Tab 可关闭检测。在控件高亮时滚动滚轮选择父级或返回子级。
- **放大镜与取色**：按住 Alt 查看像素网格、坐标和辅助线。Alt + C 复制坐标，Alt + Ctrl + C 复制颜色，Shift 切换 HEX/RGB。
- **刷新截图**：按 F5 刷新冻结画面，按住 F5 连续刷新。当前选区与标注会保留。
- **桌面悬浮球**：启动后默认显示，可从托盘菜单隐藏或重新开启。单击截图，悬停显示截图、剪贴板贴图与长截图，拖动可跨屏停靠并记住位置。截图期间自动隐藏，右键可关闭。
- **纵向长截图**：框选单个屏幕内的滚动内容，点击工具栏长截图图标或按 L。手动向下慢滚，预览中的绿框会标出当前画面。匹配不上时往回滚可继续，已拼接结果仍可导出。纯图像预览贴靠选区；右键预览可复制、保存、裁剪、暂停或重新开始。
- **标注**：矩形、椭圆、直线、箭头、画笔、荧光笔与文字，支持撤销与重做。
- **序号**：点击连续编号，拖动可附带箭头。支持修改编号、大小、外观和颜色，可移动、删除、撤销及重做。
- **马赛克与橡皮擦**：用矩形或画笔做像素化、模糊，或局部擦除标注并恢复底图。
- **桌面贴图**：截图或剪贴板图片均可贴到桌面。支持拖动、滚轮缩放、中键恢复大小、透明度、锁定、鼠标穿透、90° 旋转、快速隐藏以及 Esc 关闭。托盘「贴图管理」可找回隐藏或穿透的贴图。
- **本地 OCR**：框选后点击「复制文字」图标，使用 Windows OCR 将文字复制到剪贴板。识别语言由 Windows 已安装的语言组件提供，可以在设置中心指定。
- **设置中心**：管理截图与贴图快捷键、OCR、标注默认值、悬浮球、保存路径与格式，以及开机启动。
- **输出**：双击选区或按 Enter 复制，中键或 Ctrl + T 贴图，Ctrl + S 另存为，Ctrl + Shift + S 快速保存到上次使用的目录。截图处理在本机完成。

## 从源码构建

安装 Rust 的 `x86_64-pc-windows-msvc` 工具链、Visual Studio C++ Build Tools 和 Windows SDK。进入仓库的 `Windows` 目录后运行：

```powershell
.\scripts\build_desktop_release.ps1
```

便携版输出到 `dist/Tacklume.exe`。安装 Inno Setup 6.7 后，在同一目录执行：

```powershell
ISCC.exe .\installer\Tacklume.iss
```

安装包输出到 `dist/Tacklume-2.0.0-Setup-x64.exe`。若 `ISCC.exe` 不在 PATH 中，可从 Inno Setup 安装目录运行。

## 源码布局

| 路径 | 职责 |
| --- | --- |
| `apps/desktop` | 桌面入口、托盘、编辑器和应用图标 |
| `crates/capture` | 屏幕捕获与选区 |
| `crates/annotations` | 标注数据、历史及合成 |
| `crates/pin` | 置顶贴图窗口 |
| `crates/output` | 剪贴板与图像编码 |

项目许可证尚待确认。第三方依赖见 [第三方声明](THIRD_PARTY_NOTICES.md)。

[setup]: https://github.com/Timiocoisin/Tacklume/releases/download/v2.0.0/Tacklume-2.0.0-Setup-x64.exe
[portable]: https://github.com/Timiocoisin/Tacklume/releases/download/v2.0.0/Tacklume.exe
[release]: https://github.com/Timiocoisin/Tacklume/releases/tag/v2.0.0
