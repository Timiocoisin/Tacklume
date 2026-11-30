<p align="center"><img src="../docs/images/logo.png" width="104" height="104" alt="Tacklume 图标"></p>

<h1 align="center">Tacklume</h1>
<p align="center"><strong>Capture. Pin. Simplify.</strong></p>
<p align="center">面向 Windows 的轻量截图与贴图工具。</p>

## 下载与安装

支持 Windows 10/11 x64。安装版提供开始菜单入口和卸载程序，便携版可直接运行。

| 文件 | 用途 |
| --- | --- |
| `Tacklume-Setup-x64.exe` | Windows 安装程序 |
| `Tacklume.exe` | 免安装便携版 |

从 [GitHub Releases](https://github.com/Timiocoisin/Tacklume/releases/tag/v0.1.0) 下载。安装版和便携版尚未进行代码签名。安装或打开便携版后，Tacklume 会驻留系统托盘。按 **Ctrl+Shift+F12** 开始截图，也可以从托盘菜单启动。

![操作示意图：框选截图、添加标注、贴图或保存](../docs/images/workflow.png)

## 功能

- **区域截图**：拖动框选，移动选区或调整边缘。
- **标注**：矩形、椭圆、直线、箭头、画笔、荧光笔与文字，支持撤销与重做。
- **马赛克与遮挡**：框选区域做像素化，或用实色块盖住内容。
- **桌面贴图**：将截图置顶，按住左键拖动，右键关闭。
- **输出**：复制到剪贴板或另存为 PNG。截图处理在本机完成。

## 从源码构建

安装 Rust 的 `x86_64-pc-windows-msvc` 工具链、Visual Studio C++ Build Tools 和 Windows SDK。进入仓库的 `Windows` 目录后运行：

```powershell
.\scripts\build_desktop_release.ps1
```

便携版输出到 `dist/Tacklume.exe`。从源码打包安装程序时，先构建便携版，再使用 Inno Setup 编译 `installer/Tacklume.iss`。

## 源码布局

| 路径 | 职责 |
| --- | --- |
| `apps/desktop` | 桌面入口、托盘、编辑器和应用图标 |
| `crates/capture` | 屏幕捕获与选区 |
| `crates/annotations` | 标注数据、历史及合成 |
| `crates/pin` | 置顶贴图窗口 |
| `crates/output` | 剪贴板与图像编码 |

项目许可证尚待确认。第三方依赖见 [第三方声明](THIRD_PARTY_NOTICES.md)。
