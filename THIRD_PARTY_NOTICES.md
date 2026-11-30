# 第三方依赖

Tacklume 通过 Cargo 分发依赖声明，锁定的完整版本见 [Cargo.lock](Cargo.lock)。

| 依赖 | 用途 | 上游声明的许可证 |
| --- | --- | --- |
| [windows-rs](https://github.com/microsoft/windows-rs) 系列 | Windows API 绑定、辅助类型与绑定宏 | MIT OR Apache-2.0 |
| [proc-macro2](https://github.com/dtolnay/proc-macro2)、[quote](https://github.com/dtolnay/quote)、[syn](https://github.com/dtolnay/syn) | 构建时过程宏工具链 | MIT OR Apache-2.0 |
| [unicode-ident](https://github.com/dtolnay/unicode-ident) | 构建时 Unicode 标识符检查 | (MIT OR Apache-2.0) AND Unicode-3.0 |

依赖及其许可证随版本可能变化，具体文本由对应版本的上游包提供。此文件记录第三方依赖声明。
