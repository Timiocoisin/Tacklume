# macOS 验证记录

## 范围与环境

2026-11-30，仅开发 macOS；Windows 源码维持此前目录迁移后的内容。

本机 macOS 27.2.1、Apple silicon、Apple Swift 6.4.2。用户通过官方系统安装程序重新安装 Command Line Tools 27.2。重装后原有 Swift 5.10 私有接口残留消失，Package.swift 的 `SwiftVersion` 链接错误已解决。未手动修改系统工具链文件。

## 已通过的检查

- macOS 原生客户端 Debug 编译成功。
- `./macOS/scripts/build.sh --debug` 打包成功，产物为 `macOS/dist/Tacklume.app`。
- `codesign --verify --strict` 通过，产物为 arm64 Mach-O；Universal 与 Release 尚未本机验证。
- Shell 脚本语法、Info.plist 格式及 `git diff --check` 通过。
- 清理项目构建缓存后，曾完整运行并通过下列 8 项 Swift Testing 核心测试，总计 62.220 秒，其中首次 OCR 模型初始化约 59 秒。

| 测试 | 已验证内容 |
| --- | --- |
| rasterAndPNGPreserveOrientationAndCorners | 图像四角、方向、PNG 编解码、颜色 HEX |
| cropAndRounding | 裁剪、像素取整、越界与空选区 |
| selectionCreationMovementAndAllHandles | 反向框选、移动边界、八个手柄 |
| everyAnnotationAndHistory | 九种标注渲染、撤销重做、重做清空、遮挡像素 |
| boundaryFrontWindowAndManualFallback | 窗口候选优先级、面板候选、无候选 |
| stitchVariableStepsDuplicatesAndFooter | 不同步长、重复帧、固定页头页尾、反向滚动 |
| stitchRejectsUnmatchedAmbiguousAndLimits | 无重叠、重复图案歧义、图片大小上限 |
| englishChineseOCRAndEmptyImage | 本地中英文识别、无文字图片 |

## 当前阻塞

### 测试复现

增加第 9 项 `visionFindsRectangleBoundary` 测试后，复跑在测试模块编译阶段报错：

```text
external macro implementation type 'TestingMacros.SuiteDeclarationMacro' could not be found
plugin for module 'TestingMacros' not found
```

独立的全新项目构建目录也复现，不能认定清理缓存已经解决问题。Native 构建引擎则无法导入 Testing。已停止进一步环境修补，保留标准 Swift Testing 测试入口及失败现状。8 项历史通过记录不代表当前 9 项测试可稳定运行。新增的 Vision 矩形识别测试尚未通过。

### 实际界面验收

启动应用进程成功，无崩溃输出，采样显示主线程处于正常 AppKit 事件循环。界面控制工具读取新应用路径与 bundle ID 均超时，无法确认编辑器、工具栏、菜单栏或贴图的实际界面状态；已停止此验收环节并退出测试进程。没有将编译成功或进程存活当作实际交互通过。

## 功能状态

| 功能 | 实现 | 实际交互验收 |
| --- | --- | --- |
| 截图 | ScreenCaptureKit、多屏、选区创建/移动/缩放、取消与权限提示 | 未完成，尚未验证真实屏幕捕获与权限流程 |
| 编辑 | 九种标注、颜色线宽、中文输入控件、撤销重做、复制与 PNG 保存 | 未完成；图像核心测试有历史通过记录 |
| 贴图 | 置顶、拖动、右键关闭、关闭全部 | 未完成 |
| 取色 | sRGB 采样、逐像素放大镜、HEX/RGB、点击复制 | 未完成；像素采样核心测试有历史通过记录 |
| OCR | 本地中英文识别、可编辑结果窗口、复制全部 | 未完成；Vision 中英文识别核心测试有历史通过记录 |
| 自动边界 | 窗口候选、Vision 矩形补充、手动框选覆盖 | 未完成；候选选择测试有历史通过记录，新增 Vision 测试被测试构建阻塞 |
| 滚动长截图 | 固定区域稳定帧采集、竖直拼接、重复/反向/歧义处理、暂停/完成/取消、返回编辑器 | 未完成；合成帧拼接测试有历史通过记录，真实网页滚动尚未验证 |

CI 工作流已添加，尚未运行。应用当前是待验收的开发版本，不能标记为全部功能完成。

## 后续启动验证

新增可见启动窗口并重启应用后，界面控制已能读取 Tacklume，实际确认「开始截图」「屏幕取色」「打开图片」三个按钮；启动日志记录 launcher visible=true。此前界面读取超时不再作为当前启动阻塞。

点击「开始截图」已实际验证，应用提示缺少屏幕录制权限，尚未进入屏幕捕获。随后系统设置的屏幕录制权限页面显示 Tacklume 开关已开启，仍需重启应用验证权限是否生效。测试宏加载问题保持此前记录。
