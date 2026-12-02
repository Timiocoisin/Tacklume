<p align="center"><img src="docs/images/logo.png" width="104" height="104" alt="Tacklume 图标"></p>

<h1 align="center">Tacklume</h1>
<p align="center"><strong>Capture. Pin. Simplify.</strong></p>
<p align="center">轻量截图与贴图工具。</p>

## 下载

**Windows 10/11 x64** · [下载 2.0.0 安装包][setup] · [下载便携版][portable] · [版本说明][release]

安装后按 `Ctrl+Shift+F12` 开始截图，或使用系统托盘与桌面悬浮球。安装包提供四步安装界面，可更改安装目录、创建桌面快捷方式，并选择安装完成后是否启动。

![Tacklume 2.0 安装界面设计图：欢迎、安装选项、安装进度和完成](Windows/installer/Tacklume-2.0-Installer-Design.png)

## 功能

- **截图** · 跨屏框选、窗口与控件定位、整屏截图、放大镜取色和纵向长截图。
- **标注** · 几何图形、直线、箭头、画笔、荧光笔、文字、马赛克、橡皮擦和序号。
- **贴图** · 把截图或剪贴板图片贴到桌面，支持缩放、旋转、置顶、透明度和贴图管理。
- **复制文字** · 调用 Windows OCR，在本机识别选区中的文字并复制。
- **输出** · 复制图像、保存 PNG/JPEG 或贴图，处理在本机完成。

## 平台

| 平台 | 状态 | 文档 |
| --- | --- | --- |
| Windows | 2.0.0 · Windows 10/11 x64 | [使用说明与构建](Windows/README.md) |
| macOS | 开发中 · macOS 14+ | [使用说明与验证进展](macOS/README.md) |

两个平台在同一仓库中分别维护。Windows 便携版可通过 `./Windows/scripts/build_desktop_release.ps1` 构建，安装包使用 [Inno Setup 脚本](Windows/installer/Tacklume.iss) 打包。

## macOS 运行

安装 Swift 6 及以上的官方 Command Line Tools 或 Xcode 后运行：

```sh
./macOS/scripts/run.sh
```

使用与构建说明见 [macOS 文档](macOS/README.md)。

[setup]: https://github.com/Timiocoisin/Tacklume/releases/download/v2.0.0/Tacklume-2.0.0-Setup-x64.exe
[portable]: https://github.com/Timiocoisin/Tacklume/releases/download/v2.0.0/Tacklume.exe
[release]: https://github.com/Timiocoisin/Tacklume/releases/tag/v2.0.0
