<p align="center">
  <img src="docs/images/logo.png" width="88" height="88" alt="Tacklume 图标">
</p>
<h1 align="center">Tacklume</h1>
<p align="center"><strong>Capture. Pin. Simplify.</strong></p>
<p align="center">Windows 截图、标注与桌面贴图工具。图片在本机处理。</p>
<p align="center">
  <a href="https://github.com/Timiocoisin/Tacklume/releases/download/v0.1.0/Tacklume-Setup-x64.exe"><strong>下载 Windows 安装版</strong></a>
  · <a href="https://github.com/Timiocoisin/Tacklume/releases/download/v0.1.0/Tacklume.exe">免安装版</a>
  · <a href="https://github.com/Timiocoisin/Tacklume/releases">版本记录</a>
</p>
<p align="center"><sub>Windows 10 / 11 · x64</sub></p>

## 从截图到贴图

按 <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>F12</kbd>，或从系统托盘开始截图。拖动框选后，可以调整选区，也可以直接在图上标注。

| 操作 | 用途 |
| --- | --- |
| **标注** | 用矩形、椭圆、箭头、画笔、荧光笔或文字指出重点。支持撤销与重做。 |
| **遮挡** | 给局部区域加马赛克，或用实色块盖住内容。 |
| **贴图** | 将图片置顶。按住左键移动，右键关闭。 |
| **分享** | 复制到剪贴板，或选择文件名和位置另存为 PNG。 |

## 实际导出

<p align="center">
  <img src="docs/images/annotation-export.png" width="256" height="256" alt="Tacklume 实际导出的 PNG，展示图形、画笔和中英文标注">
</p>

图中 PNG 由 Tacklume 离屏渲染并导出，展示图形笔触、荧光笔和中英文文字的实际输出。浅色底图为示例素材。

## 安装与构建

安装版为当前用户安装，并添加开始菜单入口。免安装版解压或下载后直接运行。两个 EXE 均未签名，可通过 [SHA-256 校验文件](https://github.com/Timiocoisin/Tacklume/releases/download/v0.1.0/SHA256SUMS.txt) 核对完整性。

从源码构建需要 Rust 的 `x86_64-pc-windows-msvc` 工具链、Visual Studio C++ Build Tools 和 Windows SDK。在仓库根目录运行：

```powershell
.\scripts\build_desktop_release.ps1
```

便携版生成在 `dist/Tacklume.exe`。要打包安装版，先构建便携版，再用 Inno Setup 编译 [installer/Tacklume.iss](installer/Tacklume.iss)。

桌面入口、编辑器和图标位于 [apps/desktop](apps/desktop)；截图、标注、贴图与输出模块位于 [crates](crates)。

项目许可证尚待确认。第三方依赖见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
