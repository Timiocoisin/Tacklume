<p align="center"><img src="docs/images/logo.png" width="104" height="104" alt="Tacklume 图标"></p>

<h1 align="center">Tacklume</h1>
<p align="center"><strong>Capture. Pin. Simplify.</strong></p>
<p align="center">轻量截图与贴图工具。</p>

## 平台

| 目录 | 状态 | 说明 |
| --- | --- | --- |
| [Windows](Windows/README.md) | 1.0.0 | Windows 10/11 x64：截图、标注、贴图、复制与 PNG 保存 |
| [macOS](macOS/README.md) | 开发中 | macOS 14+ 原生客户端，功能与测试进展见验证记录 |

两个平台在同一仓库中分别维护源码、构建脚本和安装配置。公共图片位于 `docs/images`。

Windows 1.0.0 的安装包与便携版见 [Releases v1.0.0](https://github.com/Timiocoisin/Tacklume/releases/tag/v1.0.0)。

## Windows 构建

安装 Rust 的 `x86_64-pc-windows-msvc` 工具链、Visual Studio C++ Build Tools 和 Windows SDK 后，在仓库根目录运行：

```powershell
.\Windows\scripts\build_desktop_release.ps1
```

便携版输出到 `Windows/dist/Tacklume.exe`，安装包输出为 `Windows/dist/Tacklume-1.0.0-Setup-x64.exe`。完整使用与构建说明见 [Windows 文档](Windows/README.md)。

## macOS 运行

安装 Swift 6 及以上的官方 Command Line Tools 或 Xcode 后运行：

```sh
./macOS/scripts/run.sh
```

使用与构建说明见 [macOS 文档](macOS/README.md)。
